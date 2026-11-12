//! The element content ClassicAPI's XML adds to 1.12's: `mixin`, `parentKey`, `parentArray`,
//! `<KeyValues>`, `relativeKey`, `<Animations>` and the `intrinsic="true"` frame types. None of
//! it is in the 1.12 loader (`0x6edc00`–`0x6f3000`), so a file that uses none of it pays an
//! attribute or child lookup that misses and nothing else.

use mlua::{Function, ObjectLike, Table, Value};

use crate::framexml::{self, Element};

use super::{abs_dim, children_named, Loader};

/// The longest chain of frame types built over frame types that is followed.
const MAX_TYPE_HOPS: usize = 8;

/// What a tag that is no stock frame type builds.
pub(super) struct ResolvedType {
    /// The element to decorate: the instance under every XML type's content, tagged with the
    /// stock kind.
    pub(super) element: Element,
    /// The type `CreateFrame` is asked for: the stock kind, or a type composed in Lua, whose
    /// `setup` `CreateFrame` then runs.
    pub(super) create: String,
}

/// The names in a `mixin`, `inherits` or `registerForDrag` list: commas or spaces divide them.
fn list_names(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
}

/// A `boolean` `<KeyValue>`: true for text that starts with `t`, `y` or a digit from 1 to 9, and
/// for `on` and `enabled`, in any case.
fn key_value_bool(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    matches!(lower.as_bytes().first(), Some(b't' | b'y' | b'1'..=b'9'))
        || lower == "on"
        || lower == "enabled"
}

impl Loader<'_> {
    /// An element's `mixin` tables, its `parentKey` / `parentArray` and its `<KeyValues>`, in
    /// that order, on the object the element built. `owner` is the object the keys are set on,
    /// `None` for a frame, whose owner is its parent.
    pub(super) fn apply_keys(
        &mut self,
        el: &Element,
        obj: &Table,
        owner: Option<&Table>,
        dbg: &str,
    ) {
        for attr in ["mixin", "secureMixin"] {
            let Some(names) = el.attr(attr) else {
                continue;
            };
            for name in list_names(names) {
                self.apply_mixin(obj, name, dbg);
            }
        }
        let key = el.attr("parentKey").filter(|k| !k.is_empty());
        let array = el.attr("parentArray").filter(|k| !k.is_empty());
        if key.is_some() || array.is_some() {
            let owner = match owner {
                Some(o) => Some(o.clone()),
                None => obj
                    .call_method::<Option<Table>>("GetParent", ())
                    .ok()
                    .flatten(),
            };
            match owner {
                Some(owner) => {
                    if let Some(key) = key {
                        if let Err(e) = owner.set(key, obj.clone()) {
                            self.report
                                .errors
                                .push(format!("{dbg}: parentKey=\"{key}\": {e}"));
                        }
                    }
                    if let Some(array) = array {
                        if let Err(e) = push_to_array(self.lua, &owner, array, obj) {
                            self.report
                                .errors
                                .push(format!("{dbg}: parentArray=\"{array}\": {e}"));
                        }
                    }
                }
                None => self.report.warnings.push(format!(
                    "{dbg}: parentKey/parentArray on an object with no parent; skipped"
                )),
            }
        }
        for kvs in children_named(el, "KeyValues") {
            for kv in children_named(kvs, "KeyValue") {
                self.apply_key_value(kv, obj, dbg);
            }
        }
    }

    /// Copy one global table's members onto `obj`, as `Mixin(obj, table)` does.
    fn apply_mixin(&mut self, obj: &Table, name: &str, dbg: &str) {
        let Ok(Value::Table(mixin)) = self.lua.globals().get::<Value>(name) else {
            self.report
                .warnings
                .push(format!("{dbg}: Couldn't find mixin: {name}"));
            return;
        };
        for pair in mixin.pairs::<Value, Value>() {
            let Ok((k, v)) = pair else {
                continue;
            };
            if let Err(e) = obj.set(k, v) {
                self.report
                    .errors
                    .push(format!("{dbg}: mixin=\"{name}\": {e}"));
                return;
            }
        }
    }

    /// One `<KeyValue key= value= type= keyType=>`: `obj[key] = value`.
    fn apply_key_value(&mut self, kv: &Element, obj: &Table, dbg: &str) {
        let ty = kv.attr("type").unwrap_or("string");
        let Some(raw_key) = kv.attr("key") else {
            self.report
                .warnings
                .push(format!("{dbg}: <KeyValue> without a key; skipped"));
            return;
        };
        // A `nil` value is the one type that needs no text.
        let raw_value = match kv.attr("value") {
            Some(v) => v,
            None if ty.eq_ignore_ascii_case("nil") => "",
            None => {
                self.report.warnings.push(format!(
                    "{dbg}: <KeyValue key=\"{raw_key}\"> without a value; skipped"
                ));
                return;
            }
        };
        let key = self.typed_value(raw_key, kv.attr("keyType").unwrap_or("string"));
        let value = self.typed_value(raw_value, ty);
        let (Some(key), Some(value)) = (key, value) else {
            self.report.warnings.push(format!(
                "{dbg}: <KeyValue key=\"{raw_key}\"> has an unknown type; skipped"
            ));
            return;
        };
        if key.is_nil() {
            self.report.warnings.push(format!(
                "{dbg}: <KeyValue key=\"{raw_key}\"> reads as a nil key; skipped"
            ));
            return;
        }
        if let Err(e) = obj.set(key, value) {
            self.report
                .errors
                .push(format!("{dbg}: <KeyValue key=\"{raw_key}\">: {e}"));
        }
    }

    /// A `<KeyValue>`'s text read as its `type`; `None` for a type that is none of the five.
    fn typed_value(&self, text: &str, ty: &str) -> Option<Value> {
        Some(match ty.to_ascii_lowercase().as_str() {
            "string" => Value::String(self.lua.create_string(text).ok()?),
            // Single precision, as the DLL keeps it: about seven significant digits, integers
            // exact up to 16777216. Text that is no number reads as 0.
            "number" => Value::Number(f64::from(text.trim().parse::<f32>().unwrap_or(0.0))),
            "boolean" => Value::Boolean(key_value_bool(text)),
            "nil" => Value::Nil,
            // A dotted name reads one field at each dot; a step that is no table ends in nil.
            "global" => {
                let mut parts = text.split('.');
                let mut at: Value = self
                    .lua
                    .globals()
                    .get(parts.next().unwrap_or_default())
                    .unwrap_or(Value::Nil);
                for field in parts {
                    at = match at {
                        Value::Table(t) => t.get(field).unwrap_or(Value::Nil),
                        _ => Value::Nil,
                    };
                }
                at
            }
            _ => return None,
        })
    }

    /// The object a `relativeKey` path names from `obj`: `$parent` steps to the parent, any other
    /// part reads that field. `None` while a part of it is not there.
    pub(super) fn resolve_relative_key(obj: &Table, path: &str) -> Option<Table> {
        let mut at = obj.clone();
        for part in path.split('.') {
            at = if part.eq_ignore_ascii_case("$parent") {
                at.call_method::<Option<Table>>("GetParent", ())
                    .ok()
                    .flatten()?
            } else {
                match at.get::<Value>(part).ok()? {
                    Value::Table(t) => t,
                    _ => return None,
                }
            };
        }
        Some(at)
    }

    /// `registerForDrag="LeftButton, RightButton"`: `RegisterForDrag` with those names.
    pub(super) fn apply_register_for_drag(&mut self, el: &Element, wrapper: &Table, dbg: &str) {
        let Some(buttons) = el.attr("registerForDrag") else {
            return;
        };
        let names: Vec<String> = list_names(buttons).map(str::to_string).collect();
        self.call(
            wrapper,
            "RegisterForDrag",
            mlua::Variadic::from_iter(names),
            dbg,
        );
    }

    // ── intrinsic frame types ────────────────────────────────────────────────────────────────

    /// A top-level `intrinsic="true"` element: a frame type under the element's name, usable as a
    /// tag and as `CreateFrame`'s type. It builds no frame.
    pub(super) fn register_intrinsic(&mut self, el: &Element) {
        let Some(name) = el.name().filter(|n| !n.is_empty()) else {
            self.report.warnings.push(format!(
                "<{} intrinsic=\"true\"> without a name defines no frame type; skipped",
                el.tag
            ));
            return;
        };
        if el.attr("inherits").is_some_and(|i| !i.is_empty()) {
            self.report.warnings.push(format!(
                "Intrinsic frame type {name} cannot inherit; its inherits is ignored"
            ));
        }
        let taken = {
            let model = self.model();
            let templates = model.framexml_templates.borrow();
            templates.contains_key(name) || templates.keys().any(|k| k.eq_ignore_ascii_case(name))
        };
        if taken {
            self.report.warnings.push(format!(
                "Intrinsic frame type {name} is already a template; skipped"
            ));
            return;
        }
        if crate::script::object::frame_kind_from_tag(name).is_some() {
            self.report.warnings.push(format!(
                "Intrinsic frame type {name} is already a frame type; skipped"
            ));
            return;
        }
        let lower = name.to_ascii_lowercase();
        // A type the client composes itself (`EventFrame` and its kin) keeps its own definition:
        // the file that declares it in XML is the later client's copy of the same thing.
        let declared = self
            .model()
            .framexml_intrinsics
            .borrow()
            .contains_key(&lower);
        if !declared && crate::script::object::composed_type_kind(self.lua, name).is_some() {
            return;
        }
        let ty = framexml::intrinsic_type(el);
        let Some(kind) = self.stock_kind_of(&ty.tag) else {
            self.report
                .warnings
                .push(format!("Unknown frame type: {}", ty.tag));
            return;
        };
        let over = ty.tag.clone();
        self.model()
            .framexml_intrinsics
            .borrow_mut()
            .insert(lower.clone(), ty);
        let setup = self.lua.create_function(move |lua, frame: Table| {
            apply_intrinsic(lua, &frame, &lower);
            Ok(())
        });
        let registered = setup.and_then(|setup| {
            crate::script::object::register_composed_type(self.lua, name, &kind, setup, Some(&over))
        });
        if let Err(e) = registered {
            self.report
                .errors
                .push(format!("intrinsic frame type {name}: {e}"));
        }
    }

    /// The stock kind a tag ends at through XML types and types composed in Lua.
    fn stock_kind_of(&self, tag: &str) -> Option<String> {
        let mut tag = tag.to_string();
        for _ in 0..MAX_TYPE_HOPS {
            if crate::script::object::frame_kind_from_tag(&tag).is_some() {
                return Some(tag);
            }
            let next = self
                .model()
                .framexml_intrinsics
                .borrow()
                .get(&tag.to_ascii_lowercase())
                .map(|ty| ty.tag.clone());
            tag = match next {
                Some(next) => next,
                None => return crate::script::object::composed_type_kind(self.lua, &tag),
            };
        }
        None
    }

    /// An element whose tag is no stock frame type, as what it builds; `None` for a tag that
    /// names no type at all.
    pub(super) fn resolve_type(&self, el: &Element) -> Option<ResolvedType> {
        let mut element = el.clone();
        for _ in 0..MAX_TYPE_HOPS {
            if crate::script::object::registered_frame_kind(self.lua, &element.tag).is_some() {
                let create = element.tag.clone();
                return Some(ResolvedType { element, create });
            }
            let ty = self
                .model()
                .framexml_intrinsics
                .borrow()
                .get(&element.tag.to_ascii_lowercase())
                .cloned();
            match ty {
                Some(ty) => element = framexml::merge_type(&ty, &element),
                None => {
                    let kind = crate::script::object::composed_type_kind(self.lua, &element.tag)?;
                    crate::script::object::registered_frame_kind(self.lua, &kind)?;
                    let create = element.tag.clone();
                    return Some(ResolvedType {
                        element: element.retagged(&kind),
                        create,
                    });
                }
            }
        }
        None
    }

    // ── <Animations> ─────────────────────────────────────────────────────────────────────────

    /// `<Animations>`: each `<AnimationGroup>` built on `owner` (a frame or a region) through
    /// `CreateAnimationGroup`, its animations through `CreateAnimation`. A group's `OnLoad` runs
    /// as soon as the group is built.
    pub(super) fn apply_animations(&mut self, el: &Element, owner: &Table, dbg: &str) {
        for block in children_named(el, "Animations") {
            for raw in children_named(block, "AnimationGroup") {
                let group_el = self.expand_region(raw);
                let group: Table = match owner
                    .call_method("CreateAnimationGroup", group_el.name().map(str::to_string))
                {
                    Ok(g) => g,
                    Err(e) => {
                        self.report
                            .errors
                            .push(format!("{dbg}: CreateAnimationGroup: {e}"));
                        continue;
                    }
                };
                self.apply_keys(&group_el, &group, Some(owner), dbg);
                if let Some(mode) = group_el.attr("looping") {
                    self.call_region(&group, "SetLooping", mode.to_string(), dbg);
                }
                let num = |el: &Element, attr: &str| {
                    el.attr(attr).and_then(|v| v.trim().parse::<f32>().ok())
                };
                let (ox, oy) = (
                    num(&group_el, "initialOffsetX"),
                    num(&group_el, "initialOffsetY"),
                );
                if ox.is_some() || oy.is_some() {
                    self.call_region(
                        &group,
                        "SetInitialOffset",
                        (ox.unwrap_or(0.0), oy.unwrap_or(0.0)),
                        dbg,
                    );
                }
                if group_el.attr_bool("setToFinalAlpha") {
                    self.call_region(&group, "SetToFinalAlpha", true, dbg);
                }
                for raw in &group_el.children {
                    if ANIMATION_TAGS
                        .iter()
                        .any(|t| raw.tag.eq_ignore_ascii_case(t))
                    {
                        self.apply_animation(raw, &group, dbg);
                    }
                }
                if let Some(onload) = self.apply_object_scripts(&group_el, &group, dbg) {
                    if let Err(e) = onload.call::<()>(group.clone()) {
                        self.report
                            .errors
                            .push(format!("{dbg}: <AnimationGroup> OnLoad: {e}"));
                    }
                }
            }
        }
    }

    /// One animation element of a group.
    fn apply_animation(&mut self, raw: &Element, group: &Table, dbg: &str) {
        let el = self.expand_region(raw);
        let anim: Table = match group.call_method(
            "CreateAnimation",
            (el.tag.clone(), el.name().map(str::to_string)),
        ) {
            Ok(a) => a,
            Err(e) => {
                self.report
                    .errors
                    .push(format!("{dbg}: CreateAnimation(\"{}\"): {e}", el.tag));
                return;
            }
        };
        self.apply_keys(&el, &anim, Some(group), dbg);
        let num = |attr: &str| el.attr(attr).and_then(|v| v.trim().parse::<f64>().ok());
        for (attr, verb) in [
            ("target", "SetTargetName"),
            ("targetKey", "SetTargetKey"),
            ("childKey", "SetChildKey"),
            ("smoothing", "SetSmoothing"),
            ("curve", "SetCurve"),
        ] {
            if let Some(v) = el.attr(attr) {
                self.call_region(&anim, verb, v.to_string(), dbg);
            }
        }
        for (attr, verb) in [
            ("duration", "SetDuration"),
            ("startDelay", "SetStartDelay"),
            ("endDelay", "SetEndDelay"),
            ("order", "SetOrder"),
            ("change", "SetChange"),
            ("fromAlpha", "SetFromAlpha"),
            ("toAlpha", "SetToAlpha"),
            ("degrees", "SetDegrees"),
            ("radians", "SetRadians"),
        ] {
            if let Some(v) = num(attr) {
                self.call_anim(&anim, verb, v, dbg);
            }
        }
        // The pairs: a side that is not written keeps the neutral value of its kind.
        for (ax, ay, verb, neutral) in [
            ("offsetX", "offsetY", "SetOffset", 0.0),
            ("scaleX", "scaleY", "SetScale", 1.0),
            ("fromScaleX", "fromScaleY", "SetScaleFrom", 1.0),
            ("toScaleX", "toScaleY", "SetScaleTo", 1.0),
        ] {
            let (x, y) = (num(ax), num(ay));
            if x.is_some() || y.is_some() {
                self.call_anim(
                    &anim,
                    verb,
                    (x.unwrap_or(neutral), y.unwrap_or(neutral)),
                    dbg,
                );
            }
        }
        if let Some(origin) = children_named(&el, "Origin").next() {
            let (x, y) = abs_dim(children_named(origin, "Offset").next().unwrap_or(origin));
            self.call_anim(
                &anim,
                "SetOrigin",
                (
                    origin.attr("point").unwrap_or("CENTER").to_string(),
                    x.unwrap_or(0.0),
                    y.unwrap_or(0.0),
                ),
                dbg,
            );
        }
        for points in children_named(&el, "ControlPoints") {
            for raw in children_named(points, "ControlPoint") {
                let point_el = self.expand_region(raw);
                let point: Table = match anim
                    .call_method("CreateControlPoint", point_el.name().map(str::to_string))
                {
                    Ok(p) => p,
                    Err(e) => {
                        self.report
                            .errors
                            .push(format!("{dbg}: CreateControlPoint: {e}"));
                        continue;
                    }
                };
                self.apply_keys(&point_el, &point, Some(&anim), dbg);
                let side = |attr: &str| {
                    point_el
                        .attr(attr)
                        .and_then(|v| v.trim().parse::<f32>().ok())
                        .unwrap_or(0.0)
                };
                self.call_region(&point, "SetOffset", (side("offsetX"), side("offsetY")), dbg);
            }
        }
        self.apply_object_scripts(&el, &anim, dbg);
    }

    /// Call a setter an animation has only when it is of the kind the attribute belongs to: an
    /// attribute of another kind is not read.
    fn call_anim(&mut self, anim: &Table, verb: &str, args: impl mlua::IntoLuaMulti, dbg: &str) {
        if matches!(anim.get::<Value>(verb), Ok(Value::Function(_))) {
            self.call_region(anim, verb, args, dbg);
        }
    }

    /// The `<Scripts>` of an animation group or an animation: `SetScript` for each. Returns the
    /// `OnLoad`, which nothing in the object fires.
    fn apply_object_scripts(&mut self, el: &Element, obj: &Table, dbg: &str) -> Option<Function> {
        let mut onload = None;
        for scripts in children_named(el, "Scripts") {
            let owner = obj
                .call_method::<Option<String>>("GetName", ())
                .ok()
                .flatten()
                .unwrap_or_else(|| "<unnamed>".to_string());
            for handler in &scripts.children {
                let name = handler.tag.clone();
                let Some(func) = self.compile_handler(handler, obj, &name, &owner, dbg) else {
                    continue;
                };
                self.call_region(obj, "SetScript", (name.clone(), func.clone()), dbg);
                if name.eq_ignore_ascii_case("OnLoad") {
                    onload = Some(func);
                }
            }
        }
        onload
    }
}

/// The animation elements a group holds.
const ANIMATION_TAGS: [&str; 6] = [
    "Animation",
    "Alpha",
    "Translation",
    "Scale",
    "Rotation",
    "Path",
];

/// Append `obj` to the list at `owner[array]`, making the list when the field holds none.
fn push_to_array(lua: &mlua::Lua, owner: &Table, array: &str, obj: &Table) -> mlua::Result<()> {
    let list = match owner.get::<Value>(array)? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            owner.set(array, t.clone())?;
            t
        }
    };
    list.raw_set(list.raw_len() + 1, obj.clone())
}

/// Give an existing frame the content of the XML frame type `name` (lowercased): the `setup` of
/// the composed type [`Loader::register_intrinsic`] registers, so the part of
/// `CreateFrame("Type")` that the tag form does through [`Loader::resolve_type`]. Warnings and
/// errors go to the model's warning list, as a template's do there.
pub(super) fn apply_intrinsic(lua: &mlua::Lua, wrapper: &Table, name: &str) {
    let no_files = |_: &str| -> Option<Vec<u8>> { None };
    let mut loader = Loader {
        lua,
        files: &no_files,
        path: String::new(),
        report: super::LoadReport::default(),
        warned: std::collections::HashSet::new(),
        deferred_anchors: Vec::new(),
    };
    let (own_name, parent_name) = loader.frame_names(wrapper);
    let self_name = own_name.clone().unwrap_or_else(|| parent_name.clone());
    let dbg = format!(
        "CreateFrame(\"{name}\", \"{}\")",
        own_name.as_deref().unwrap_or("<unnamed>")
    );
    // The type's own content under every type it is built over, the deepest first.
    let mut element: Option<Element> = None;
    let mut tag = name.to_string();
    let mut composed_base = None;
    for _ in 0..MAX_TYPE_HOPS {
        let ty = loader
            .model()
            .framexml_intrinsics
            .borrow()
            .get(&tag.to_ascii_lowercase())
            .cloned();
        let Some(ty) = ty else {
            if crate::script::object::frame_kind_from_tag(&tag).is_none() {
                composed_base = Some(tag.clone());
            }
            break;
        };
        tag = ty.tag.clone();
        element = Some(match element {
            Some(over) => framexml::merge_type(&ty, &over),
            None => ty,
        });
    }
    let Some(element) = element else {
        return;
    };
    if let Some(base) = composed_base {
        if let Err(e) = crate::script::object::run_composed_setup(lua, &base, wrapper) {
            loader.report.errors.push(format!("{dbg}: {base}: {e}"));
        }
    }
    let kind = wrapper
        .call_method::<Option<String>>("GetObjectType", ())
        .ok()
        .flatten()
        .unwrap_or(tag);
    loader.decorate(
        &element.retagged(&kind),
        wrapper,
        &self_name,
        &parent_name,
        &dbg,
    );
    let mut model = loader.model();
    for line in loader.report.warnings.iter().chain(&loader.report.errors) {
        model.record_warning(line.clone());
    }
}

//! Tests for the element content ClassicAPI's XML adds to 1.12's (`loader/extensions.rs`).

use crate::framexml;
use crate::loader::*;
use crate::script::UiScript;

fn no_files(_: &str) -> Option<Vec<u8>> {
    None
}

fn parse(text: &str) -> framexml::ParsedDocument {
    framexml::parse(text).expect("valid FrameXML")
}

/// Load one document into a fresh VM and return both; the load must raise nothing.
fn loaded(xml: &str) -> (UiScript, LoadReport) {
    let s = UiScript::new().unwrap();
    let report = load(&s, &parse(xml), &no_files);
    assert!(report.errors.is_empty(), "errors: {:?}", report.errors);
    (s, report)
}

/// Assert each Lua expression on its own, so a failure names the one that is false.
fn check(s: &UiScript, prelude: &str, exprs: &[&str]) {
    for expr in exprs {
        let got = s.eval::<mlua::Value>(&format!("{prelude}\nreturn {expr}"));
        assert!(
            matches!(got, Ok(mlua::Value::Boolean(true))),
            "`{expr}` is {got:?}"
        );
    }
}

fn loaded_after(lua: &str, xml: &str) -> (UiScript, LoadReport) {
    let s = UiScript::new().unwrap();
    s.run(lua).unwrap();
    let report = load(&s, &parse(xml), &no_files);
    assert!(report.errors.is_empty(), "errors: {:?}", report.errors);
    (s, report)
}

#[test]
fn parent_key_names_frames_regions_and_state_textures_before_the_parents_onload() {
    let (s, report) = loaded(
        r#"<Ui>
            <Button name="KeyRow" virtual="true">
                <Layers><Layer level="ARTWORK">
                    <Texture parentKey="Icon" file="Interface\Icons\Temp"/>
                    <FontString parentKey="Label"/>
                </Layer></Layers>
                <NormalTexture parentKey="Normal" file="Interface\Buttons\Up"/>
                <ButtonText parentKey="Text"/>
            </Button>
            <Frame name="KeyHost">
                <Frames>
                    <Button parentKey="Close" inherits="KeyRow"/>
                    <Frame parentKey="Body">
                        <Frames><Frame parentKey="Inner"/></Frames>
                    </Frame>
                </Frames>
                <Scripts><OnLoad>
                    seen = this.Close ~= nil and this.Body.Inner ~= nil
                        and this.Close.Icon ~= nil
                </OnLoad></Scripts>
            </Frame>
        </Ui>"#,
    );
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(s.eval::<bool>("return seen").unwrap());
    assert!(s
        .eval::<bool>(
            r#"local c = KeyHost.Close
            return c:GetParent() == KeyHost
                and c.Icon:GetObjectType() == "Texture"
                and c.Label:GetObjectType() == "FontString"
                and c.Normal == c:GetNormalTexture()
                and c.Text == c:GetFontString()
                and KeyHost.Body.Inner:GetParent() == KeyHost.Body"#
        )
        .unwrap());
    // The template's key is set on a frame `CreateFrame` builds from it too.
    assert!(s
        .eval::<bool>(
            r#"local b = CreateFrame("Button", nil, KeyHost, "KeyRow")
            return b.Icon ~= nil and b.Icon ~= KeyHost.Close.Icon"#
        )
        .unwrap());
}

#[test]
fn parent_array_appends_in_document_order() {
    let (s, _) = loaded(
        r#"<Ui>
            <Frame name="ArrayHost">
                <Layers><Layer>
                    <Texture name="$parentA" parentArray="Pieces"/>
                    <Texture name="$parentB" parentArray="Pieces"/>
                </Layer></Layers>
                <Frames><Frame name="$parentTab" parentArray="Tabs"/></Frames>
            </Frame>
        </Ui>"#,
    );
    assert!(s
        .eval::<bool>(
            r#"return table.getn(ArrayHost.Pieces) == 2
                and ArrayHost.Pieces[1] == ArrayHostA and ArrayHost.Pieces[2] == ArrayHostB
                and ArrayHost.Tabs[1] == ArrayHostTab"#
        )
        .unwrap());
}

#[test]
fn a_method_handler_calls_the_objects_field_at_call_time_with_the_script_arguments() {
    let (mut s, report) = loaded_after(
        r#"MethodMixin = {}
        function MethodMixin:OnLoad() self.loaded = (self.loaded or 0) + 1 end
        function MethodMixin:OnEvent(event, a) self.got = event .. ":" .. tostring(a) end
        function MethodMixin:OnShow() self.shown = "first" end"#,
        r#"<Ui>
            <Frame name="MethodFrame" mixin="MethodMixin" hidden="true">
                <Scripts>
                    <OnLoad method="OnLoad"/>
                    <OnEvent method="OnEvent"/>
                    <OnShow method="OnShow"/>
                    <OnHide method="Missing"/>
                </Scripts>
            </Frame>
        </Ui>"#,
    );
    assert_eq!(s.eval::<i64>("return MethodFrame.loaded").unwrap(), 1);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("method=\"Missing\"")),
        "{:?}",
        report.warnings
    );
    s.run(r#"MethodFrame:RegisterEvent("PLAYER_LOGIN")"#)
        .unwrap();
    s.fire_event(
        "PLAYER_LOGIN",
        vec![crate::script::ScriptValue::Str("7".into())],
    );
    assert_eq!(
        s.eval::<String>("return MethodFrame.got").unwrap(),
        "PLAYER_LOGIN:7"
    );
    // The field is read when the script runs: a replaced method is the one called, and a
    // missing one is no error.
    s.run(
        r#"function MethodFrame:OnShow() self.shown = "second" end
        MethodFrame:Show() MethodFrame:Hide()"#,
    )
    .unwrap();
    assert_eq!(
        s.eval::<String>("return MethodFrame.shown").unwrap(),
        "second"
    );
    assert!(s.take_errors().is_empty());
}

#[test]
fn an_anchor_reads_its_own_x_and_y_and_a_relative_key_path() {
    let (s, report) = loaded(
        r#"<Ui>
            <Frame name="AnchorHost">
                <Size x="100" y="50"/>
                <Anchors><Anchor point="TOPLEFT" x="12"/></Anchors>
                <Layers><Layer>
                    <Texture parentKey="Late">
                        <Anchors><Anchor point="LEFT" relativeKey="$parent.Icon" relativePoint="RIGHT" y="-3"/></Anchors>
                    </Texture>
                    <Texture parentKey="Icon">
                        <Anchors><Anchor point="CENTER" x="4" y="5"><Offset x="1" y="2"/></Anchor></Anchors>
                    </Texture>
                    <Texture parentKey="Lost">
                        <Anchors><Anchor point="LEFT" relativeKey="$parent.Nothing"/></Anchors>
                    </Texture>
                </Layer></Layers>
                <Frames>
                    <Frame parentKey="Child">
                        <Anchors><Anchor point="TOP" relativeKey="$parent.Icon" relativePoint="BOTTOM" x="0" y="-8"/></Anchors>
                    </Frame>
                </Frames>
            </Frame>
        </Ui>"#,
    );
    assert_eq!(
        s.eval::<(f64, f64)>("local _, _, _, x, y = AnchorHost:GetPoint(1) return x, y")
            .unwrap(),
        (12.0, 0.0)
    );
    // An `<Offset>` child wins over the attributes.
    assert_eq!(
        s.eval::<(f64, f64)>("local _, _, _, x, y = AnchorHost.Icon:GetPoint(1) return x, y")
            .unwrap(),
        (1.0, 2.0)
    );
    // A key a later sibling sets resolves once the frame is built.
    check(
        &s,
        r#"local p, rel, rp, x, y = AnchorHost.Late:GetPoint(1)
        local cp, crel, crp, cx, cy = AnchorHost.Child:GetPoint(1)"#,
        &[
            "AnchorHost.Late:GetNumPoints() == 1",
            "rel == AnchorHost.Icon",
            r#"rp == "RIGHT""#,
            "x == 0 and y == -3",
            "crel == AnchorHost.Icon",
            r#"crp == "BOTTOM""#,
            "cy == -8",
        ],
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("Couldn't find relative frame: $parent.Nothing")),
        "{:?}",
        report.warnings
    );
}

#[test]
fn key_values_read_each_type_and_a_template_entry_applies_first() {
    let (s, report) = loaded_after(
        r#"KV_COLORS = { Warm = { Red = "r" } } KV_TABLE = {}"#,
        r#"<Ui>
            <Frame name="KVTemplate" virtual="true">
                <KeyValues>
                    <KeyValue key="layoutIndex" value="1" type="number"/>
                    <KeyValue key="fromTemplate" value="yes"/>
                    <KeyValue key="cleared" value="set"/>
                </KeyValues>
            </Frame>
            <Frame name="KVFrame" inherits="KVTemplate">
                <KeyValues>
                    <KeyValue key="layoutIndex" value="3" type="number"/>
                    <KeyValue key="big" value="16777217" type="number"/>
                    <KeyValue key="title" value="Options"/>
                    <KeyValue key="yes" value="Yes" type="boolean"/>
                    <KeyValue key="digit" value="7" type="boolean"/>
                    <KeyValue key="zero" value="0" type="boolean"/>
                    <KeyValue key="on" value="ON" type="boolean"/>
                    <KeyValue key="no" value="false" type="boolean"/>
                    <KeyValue key="tbl" value="KV_TABLE" type="global"/>
                    <KeyValue key="deep" value="KV_COLORS.Warm.Red" type="global"/>
                    <KeyValue key="cleared" type="nil"/>
                    <KeyValue key="5" keyType="number" value="five"/>
                    <KeyValue value="orphan"/>
                    <KeyValue key="novalue"/>
                    <KeyValue key="odd" value="1" type="colour"/>
                </KeyValues>
                <Layers><Layer>
                    <Texture parentKey="Tex"><KeyValues><KeyValue key="tag" value="t"/></KeyValues></Texture>
                </Layer></Layers>
                <Scripts><OnLoad>kvAtLoad = this.layoutIndex</OnLoad></Scripts>
            </Frame>
        </Ui>"#,
    );
    assert_eq!(s.eval::<f64>("return kvAtLoad").unwrap(), 3.0);
    assert!(s
        .eval::<bool>(
            r#"local f = KVFrame
            return f.fromTemplate == "yes" and f.title == "Options" and f.big == 16777216
                and f.yes == true and f.digit == true and f.zero == false and f.on == true
                and f.no == false and f.tbl == KV_TABLE and f.deep == "r" and f.cleared == nil
                and f[5] == "five" and f.novalue == nil and f.odd == nil and f.Tex.tag == "t""#
        )
        .unwrap());
    let skipped = report
        .warnings
        .iter()
        .filter(|w| w.contains("<KeyValue"))
        .count();
    assert_eq!(skipped, 3, "{:?}", report.warnings);
}

#[test]
fn mixins_apply_template_first_then_the_elements_own_and_an_unknown_one_warns() {
    let (s, report) = loaded_after(
        r#"MixA = { who = "A", a = 1 } MixB = { who = "B", b = 2 } MixC = { who = "C", c = 3 }
        function MixA:Hello() return "hello " .. self.who end"#,
        r#"<Ui>
            <Frame name="MixTemplate" virtual="true" mixin="MixA, MixB"/>
            <Frame name="MixFrame" inherits="MixTemplate" mixin="NoSuchMixin MixC">
                <KeyValues><KeyValue key="c" value="30" type="number"/></KeyValues>
                <Layers><Layer><Texture parentKey="Tex" mixin="MixB"/></Layer></Layers>
                <Scripts><OnLoad>mixAtLoad = this:Hello()</OnLoad></Scripts>
            </Frame>
        </Ui>"#,
    );
    assert_eq!(s.eval::<String>("return mixAtLoad").unwrap(), "hello C");
    assert!(s
        .eval::<bool>(
            r#"local f = MixFrame
            return f.a == 1 and f.b == 2 and f.c == 30 and f.Tex.b == 2
                and CreateFrame("Frame", nil, nil, "MixTemplate").who == "B""#
        )
        .unwrap());
    let missing: Vec<_> = report
        .warnings
        .iter()
        .filter(|w| w.contains("Couldn't find mixin"))
        .collect();
    assert_eq!(missing.len(), 1, "{:?}", report.warnings);
    assert!(missing[0].contains("NoSuchMixin"));
}

#[test]
fn an_inherit_attribute_chains_a_handler_with_the_templates() {
    let (s, _) = loaded(
        r#"<Ui>
            <Script>chain = ""</Script>
            <Frame name="ChainTemplate" virtual="true">
                <Scripts>
                    <OnLoad>chain = chain .. "T"</OnLoad>
                    <OnShow>chain = chain .. "t"</OnShow>
                    <OnHide>chain = chain .. "h"</OnHide>
                </Scripts>
            </Frame>
            <Frame name="ChainPre" inherits="ChainTemplate" hidden="true">
                <Scripts>
                    <OnLoad inherit="prepend">chain = chain .. "P"</OnLoad>
                    <OnShow inherit="append">chain = chain .. "a"</OnShow>
                    <OnHide>chain = chain .. "H"</OnHide>
                </Scripts>
            </Frame>
        </Ui>"#,
    );
    assert_eq!(s.eval::<String>("return chain").unwrap(), "PT");
    s.run("chain = '' ChainPre:Show() ChainPre:Hide()").unwrap();
    assert_eq!(s.eval::<String>("return chain").unwrap(), "taH");
}

#[test]
fn an_inherits_list_applies_each_template_and_names_the_one_it_cannot_find() {
    let (s, report) = loaded(
        r#"<Ui>
            <Frame name="ListHost"/>
            <Frame name="ListOne" virtual="true" parent="ListHost">
                <Size x="10" y="10"/>
                <KeyValues><KeyValue key="from" value="one"/><KeyValue key="one" value="1"/></KeyValues>
            </Frame>
            <Frame name="ListTwo" virtual="true">
                <Size x="20" y="20"/>
                <KeyValues><KeyValue key="from" value="two"/></KeyValues>
            </Frame>
            <Frame name="ListFrame" inherits="ListOne, Nowhere ListTwo"/>
        </Ui>"#,
    );
    assert!(s
        .eval::<bool>(
            r#"return ListFrame.from == "two" and ListFrame.one == "1"
                and ListFrame:GetWidth() == 20 and ListFrame:GetParent() == ListHost"#
        )
        .unwrap());
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.contains("Couldn't find inherited node: Nowhere")),
        "{:?}",
        report.warnings
    );
}

const INTRINSIC: &str = r#"<Ui>
    <Script>
        order = ""
        TypeMixin = { kind = "type" }
        function TypeMixin:OnLoad_Intrinsic() order = order .. "[load]" self.typed = true end
        function TypeMixin:OnShow_Intrinsic() order = order .. "[post]" end
        RowMixin = { kind = "row" }
    </Script>
    <Button name="MyType" mixin="TypeMixin" intrinsic="true">
        <Size x="30" y="30"/>
        <Layers><Layer><Texture parentKey="Bg"/></Layer></Layers>
        <Scripts>
            <OnLoad method="OnLoad_Intrinsic"/>
            <OnShow method="OnShow_Intrinsic" intrinsicOrder="postcall"/>
            <OnHide>order = order .. "[pre]"</OnHide>
        </Scripts>
    </Button>
    <Frame name="RowTemplate" virtual="true" mixin="RowMixin">
        <Size x="40" y="40"/>
    </Frame>
</Ui>"#;

#[test]
fn an_intrinsic_element_defines_a_frame_type_for_tags_and_for_create_frame() {
    let mut s = UiScript::new().unwrap();
    let report = load(&s, &parse(INTRINSIC), &no_files);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert_eq!(report.frames, 0, "the type element builds no frame");
    assert!(s.eval::<bool>("return MyType == nil").unwrap());

    let report = load(
        &s,
        &parse(
            r#"<Ui>
                <MyType name="TypedRow" inherits="RowTemplate" hidden="true">
                    <Scripts>
                        <OnLoad>order = order .. "(load)"</OnLoad>
                        <OnShow>order = order .. "(show)"</OnShow>
                    </Scripts>
                </MyType>
            </Ui>"#,
        ),
        &no_files,
    );
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    // The type's part of `OnLoad` runs before the frame's own, once each.
    assert_eq!(s.eval::<String>("return order").unwrap(), "[load](load)");
    assert!(s
        .eval::<bool>(
            r#"local f = TypedRow
            return f:GetObjectType() == "Button" and f.typed and f.kind == "row"
                and f.Bg ~= nil and f:GetWidth() == 40"#
        )
        .unwrap());
    // The intrinsic parts stay under a handler the frame is given later.
    s.run(
        r#"order = ""
        TypedRow:SetScript("OnShow", function() order = order .. "(new)" end)
        TypedRow:SetScript("OnHide", function() order = order .. "(hide)" end)
        TypedRow:Show() TypedRow:Hide()"#,
    )
    .unwrap();
    assert_eq!(
        s.eval::<String>("return order").unwrap(),
        "(new)[post][pre](hide)"
    );

    s.run(
        r#"order = ""
        made = CreateFrame("MyType", "MadeRow", UIParent, "RowTemplate")"#,
    )
    .unwrap();
    // A visible frame's post-load hook fires its OnShow after the OnLoad (`0x76a3b3`).
    assert!(s
        .eval::<bool>(
            r#"return order == "[load][post]" and made:GetObjectType() == "Button" and made.typed
                and made.kind == "row" and made.Bg ~= nil and made:GetWidth() == 40"#
        )
        .unwrap());
    assert!(s.take_errors().is_empty());
}

#[test]
fn a_type_definition_that_cannot_stand_is_refused_with_a_warning() {
    let (s, report) = loaded(
        r#"<Ui>
            <Frame name="TakenName" virtual="true"/>
            <Frame intrinsic="true"/>
            <Frame name="TakenName" intrinsic="true"/>
            <Frame name="Button" intrinsic="true"/>
            <Frame name="HeirType" intrinsic="true" inherits="TakenName"/>
            <NoSuchBase name="Baseless" intrinsic="true"/>
            <Frame name="EventFrame" intrinsic="true"/>
            <Baseless name="NeverBuilt"/>
        </Ui>"#,
    );
    let has = |needle: &str| report.warnings.iter().any(|w| w.contains(needle));
    assert!(has("without a name"), "{:?}", report.warnings);
    assert!(
        has("TakenName is already a template"),
        "{:?}",
        report.warnings
    );
    assert!(
        has("Button is already a frame type"),
        "{:?}",
        report.warnings
    );
    assert!(has("HeirType cannot inherit"), "{:?}", report.warnings);
    assert!(
        has("Unknown frame type: NoSuchBase"),
        "{:?}",
        report.warnings
    );
    assert!(has("Unknown frame type: Baseless"), "{:?}", report.warnings);
    // The type that only lost its `inherits` exists; the client's own `EventFrame` is kept.
    assert!(s
        .eval::<bool>(
            r#"return CreateFrame("HeirType") ~= nil
                and CreateFrame("EventFrame").RegisterCallback ~= nil"#
        )
        .unwrap());
}

#[test]
fn a_composed_type_is_a_tag_and_a_type_may_be_built_over_it() {
    let (s, report) = loaded(
        r#"<Ui>
            <Script>shown = 0</Script>
            <EventButton name="OverEvent" intrinsic="true">
                <KeyValues><KeyValue key="over" value="1"/></KeyValues>
            </EventButton>
            <EventFrame name="TagEvent" hidden="true"/>
            <OverEvent name="TagOver"/>
            <Cooldown name="TagCooldown"/>
        </Ui>"#,
    );
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(s
        .eval::<bool>(
            r#"TagEvent:RegisterCallback("OnShow", function() shown = shown + 1 end, TagEvent)
            TagEvent:Show()
            return shown == 1 and TagEvent:GetObjectType() == "Frame"
                and TagOver:GetObjectType() == "Button" and TagOver.over == "1"
                and TagOver.RegisterCallback ~= nil
                and CreateFrame("OverEvent").RegisterCallback ~= nil
                and TagCooldown.SetCooldown ~= nil"#
        )
        .unwrap());
}

#[test]
fn texture_extras_reach_their_setters() {
    let (s, report) = loaded(
        r#"<Ui>
            <Frame name="TexHost">
                <Layers>
                    <Layer level="BORDER" textureSubLevel="2">
                        <Texture parentKey="Layered"/>
                        <Texture parentKey="Own" textureSubLevel="-3"/>
                    </Layer>
                    <Layer level="ARTWORK">
                        <MaskTexture parentKey="Mask" file="Interface\Masks\Circle">
                            <MaskedTextures>
                                <MaskedTexture childKey="Icon"/>
                                <MaskedTexture target="$parentNamed"/>
                                <MaskedTexture childKey="Nowhere"/>
                            </MaskedTextures>
                        </MaskTexture>
                        <Texture parentKey="Unknown" file="Interface\Icons\Temp" atlas="no-such-atlas"/>
                    </Layer>
                    <Layer level="OVERLAY">
                        <Texture parentKey="Icon" file="Interface\Icons\Temp"/>
                        <Texture name="$parentNamed" file="Interface\Icons\Temp"/>
                    </Layer>
                </Layers>
                <Frames><Frame parentKey="Flat" useParentLevel="true" registerForDrag="LeftButton, RightButton"/></Frames>
            </Frame>
        </Ui>"#,
    );
    check(
        &s,
        r#"local h = TexHost
        local l1, s1 = h.Layered:GetDrawLayer()
        local l2, s2 = h.Own:GetDrawLayer()"#,
        &[
            r#"l1 == "BORDER""#,
            "h.Icon:GetMaskTexture(1) == h.Mask",
            "TexHostNamed:GetMaskTexture(1) == h.Mask",
            "h.Unknown:GetTexture() ~= nil",
            "h.Flat:IsUsingParentLevel() == true",
        ],
    );
    let unattached = report
        .warnings
        .iter()
        .filter(|w| w.contains("<MaskedTexture> names no texture"))
        .count();
    assert_eq!(unattached, 1, "{:?}", report.warnings);
}

#[test]
fn animations_build_groups_on_frames_and_regions_before_onload() {
    let (s, report) = loaded_after(
        "AnimMixin = { mixed = true }",
        r#"<Ui>
            <AnimationGroup name="PulseTemplate" virtual="true" looping="BOUNCE">
                <Alpha change="-0.5" duration="0.4" smoothing="IN_OUT"/>
            </AnimationGroup>
            <Frame name="AnimHost">
                <Layers><Layer>
                    <Texture parentKey="Glow">
                        <Animations>
                            <AnimationGroup parentKey="Spin">
                                <Rotation degrees="90" duration="1"><Origin point="LEFT" x="2" y="3"/></Rotation>
                            </AnimationGroup>
                        </Animations>
                    </Texture>
                </Layer></Layers>
                <Animations>
                    <AnimationGroup parentKey="Pulse" inherits="PulseTemplate" mixin="AnimMixin">
                        <KeyValues><KeyValue key="tag" value="pulse"/></KeyValues>
                        <Scripts>
                            <OnLoad>groupLoaded = self.tag</OnLoad>
                            <OnFinished>finished = true</OnFinished>
                        </Scripts>
                    </AnimationGroup>
                    <AnimationGroup parentKey="FlashIn" parentArray="Groups" setToFinalAlpha="true">
                        <Alpha parentKey="Fade" childKey="Glow" fromAlpha="0" toAlpha="1" duration="0.3" order="2"/>
                        <Scale scaleX="2" duration="0.2"/>
                        <Translation offsetY="-5" duration="0.2"/>
                        <Path curve="SMOOTH" duration="2">
                            <ControlPoints>
                                <ControlPoint offsetX="50" offsetY="20"/>
                                <ControlPoint parentKey="End" offsetX="100"/>
                            </ControlPoints>
                        </Path>
                    </AnimationGroup>
                </Animations>
                <Scripts><OnLoad>atLoad = this.Pulse ~= nil and this.FlashIn.Fade ~= nil</OnLoad></Scripts>
            </Frame>
        </Ui>"#,
    );
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(s.eval::<bool>("return atLoad").unwrap());
    assert_eq!(s.eval::<String>("return groupLoaded").unwrap(), "pulse");
    check(
        &s,
        r#"local h = AnimHost
        local pulse = h.Pulse:GetAnimations()
        local fade, scale, move, path = h.FlashIn:GetAnimations()
        local sx, sy = scale:GetScale()
        local mx, my = move:GetOffset()
        local p1, p2 = path:GetControlPoints()
        local ex, ey = p2:GetOffset()
        local spin = h.Glow.Spin:GetAnimations()
        local op, ox, oy = spin:GetOrigin()"#,
        &[
            "h.Pulse.mixed",
            r#"h.Pulse:GetLooping() == "BOUNCE""#,
            r#"pulse:GetObjectType() == "Alpha""#,
            "pulse:GetDuration() == 0.4",
            r#"pulse:GetSmoothing() == "IN_OUT""#,
            r#"h.Pulse:GetScript("OnFinished") ~= nil"#,
            "h.Groups[1] == h.FlashIn",
            "h.FlashIn:IsSetToFinalAlpha()",
            "fade == h.FlashIn.Fade",
            "fade:GetToAlpha() == 1",
            "fade:GetOrder() == 2",
            "sx == 2 and sy == 1",
            "mx == 0 and my == -5",
            r#"path:GetCurve() == "SMOOTH""#,
            "path.End == p2",
            "ex == 100 and ey == 0",
            "spin:GetDegrees() == 90",
            r#"op == "LEFT" and ox == 2 and oy == 3"#,
        ],
    );
}

#[test]
fn the_later_clients_script_names_are_accepted() {
    let s = UiScript::new().unwrap();
    s.run(
        r#"local f = CreateFrame("Frame")
        local fn = function() end
        for _, kind in ipairs({ "OnAttributeChanged", "OnEnable", "OnDisable", "OnMinMaxChanged",
                "OnCharComposition", "OnCooldownDone", "OnTooltipSetFrameStack" }) do
            f:SetScript(kind, fn)
            assert(f:GetScript(kind) == fn, kind)
            assert(f:HasScript(kind), kind)
        end"#,
    )
    .unwrap();
}

#[test]
fn a_button_font_element_takes_its_font_object_from_style() {
    let (s, _) = loaded(
        r#"<Ui>
            <Button name="StyleButton" text="Click">
                <NormalFont style="GameFontHighlight"/>
            </Button>
        </Ui>"#,
    );
    assert!(s
        .eval::<bool>("return StyleButton:GetTextFontObject() == GameFontHighlight")
        .unwrap());
}

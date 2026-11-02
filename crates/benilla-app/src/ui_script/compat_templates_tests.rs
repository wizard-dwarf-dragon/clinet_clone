//! `assets/ui/CompatTemplates.xml`: the ClassicAPI-era templates addons inherit by name. The
//! methods behind the secure family live in `benilla-ui`'s `compat/classic_api/secure.rs` and are
//! tested there; what needs this crate is the templates themselves, since `assets/ui` is ours.

use benilla_ui::script::UiScript;

use super::test_ui::load_ui as load_xml;

fn harness() -> UiScript {
    let s = UiScript::new().unwrap();
    load_xml(&s, "CompatTemplates.xml");
    s
}

/// Ace3 names `BackdropTemplate` and `DialogBorderOpaqueTemplate` unguarded
/// (`AceGUIContainer-Frame.lua:179`, `AceConfigDialog-3.0.lua:573`), so a missing one raises
/// inside the library. `BackdropTemplate` is deliberately empty: 1.12's backdrop methods are
/// native, so a frame inheriting it already answers all four.
#[test]
fn the_backdrop_and_dialog_templates_resolve_and_the_mixin_is_announced() {
    let s = harness();
    s.run(
        r#"
        plain = CreateFrame("Frame", "BdPlain", nil, "BackdropTemplate")
        bordered = CreateFrame("Frame", "BdBordered", nil, "DialogBorderOpaqueTemplate")
        opaque = CreateFrame("Frame", "BdSoft", nil, "DialogBorderTemplate")
        "#,
    )
    .unwrap();
    // The idiom every 9.0-aware addon writes, and the reason the mixin table has to exist.
    assert_eq!(
        s.eval::<String>(r#"return BackdropTemplateMixin and "BackdropTemplate" or "nil""#)
            .unwrap(),
        "BackdropTemplate"
    );
    for m in ["SetBackdrop", "GetBackdrop", "SetBackdropColor"] {
        assert_eq!(
            s.eval::<String>(&format!("return type(BdPlain.{m})"))
                .unwrap(),
            "function",
            "{m} is native on 1.12, so the template needs no row for it"
        );
    }
    // The border carries art; the plain one is empty by design.
    assert!(
        s.eval::<bool>("return BdBordered:GetBackdrop() ~= nil")
            .unwrap(),
        "DialogBorderOpaqueTemplate draws a backdrop"
    );
    assert!(
        s.eval::<bool>("return BdPlain:GetBackdrop() == nil")
            .unwrap(),
        "BackdropTemplate paints nothing of its own"
    );
    // `Mixin()` must not shadow the native methods with recursing forwards — there are no getter
    // rows for exactly that reason, so a mixed-in frame still answers its own colour. Asserted on
    // the bordered frame, because a colour on `BackdropTemplate` has no backdrop to tint: 1.12's
    // setter needs one, so the empty template reads back the default.
    s.run(
        r#"BdBordered:SetBackdropColor(0.25, 0.5, 0.75, 1)
           Mixin(BdBordered, BackdropTemplateMixin)"#,
    )
    .unwrap();
    let (r, g, b) = s
        .eval::<(f32, f32, f32)>("local r, g, b = BdBordered:GetBackdropColor() return r, g, b")
        .unwrap();
    // Within a byte: the colour round-trips through 8 bits per channel, as 1.12 stores a vertex
    // colour, so 0.25 comes back as 64/255. What is being asserted is that it answers *its own*
    // colour at all — a forwarding getter row would have recursed here instead.
    let within_a_byte = |got: f32, want: f32| (got - want).abs() <= 1.0 / 255.0;
    assert!(
        within_a_byte(r, 0.25) && within_a_byte(g, 0.5) && within_a_byte(b, 0.75),
        "got ({r}, {g}, {b})"
    );
}

/// `SecureActionButtonTemplate`'s one behaviour that is plain dispatch rather than anything
/// protected: `type="click"` clicks the frame named by `clickbutton`. That is how Cinematic's
/// wheels reach the game's own menu buttons (`MenuWheel.lua:357`).
#[test]
fn a_secure_action_button_of_type_click_clicks_the_frame_it_names() {
    let s = harness();
    s.run(
        r#"
        clicked = 0
        target = CreateFrame("Button", "ClickTarget")
        ClickTarget:SetScript("OnClick", function() clicked = clicked + 1 end)
        act = CreateFrame("Button", "ActBtn", nil, "SecureActionButtonTemplate")
        ActBtn:SetAttribute("type", "click")
        ActBtn:SetAttribute("clickbutton", ClickTarget)
        "#,
    )
    .unwrap();
    s.run("ActBtn:Click()").unwrap();
    assert_eq!(s.eval::<i64>("return clicked").unwrap(), 1);

    // A name string resolves through `_G`, which the real template accepts too.
    s.run(r#"ActBtn:SetAttribute("clickbutton", "ClickTarget")"#)
        .unwrap();
    s.run("ActBtn:Click()").unwrap();
    assert_eq!(s.eval::<i64>("return clicked").unwrap(), 2);

    // No type at all is a no-op, not a raise: an unconfigured secure button is inert upstream.
    s.run(r#"ActBtn:SetAttribute("type", nil)"#).unwrap();
    s.run("ActBtn:Click()").unwrap();
    assert_eq!(s.eval::<i64>("return clicked").unwrap(), 2);

    // The per-button key wins over the plain one, which is the lookup order upstream documents
    // and how a wheel gives each mouse button its own action.
    s.run(
        r#"other = CreateFrame("Button", "OtherTarget")
           othered = 0
           OtherTarget:SetScript("OnClick", function() othered = othered + 1 end)
           ActBtn:SetAttribute("type", "click")
           ActBtn:SetAttribute("clickbutton", ClickTarget)
           ActBtn:SetAttribute("clickbutton-RightButton", OtherTarget)"#,
    )
    .unwrap();
    s.run(r#"ActBtn:Click("RightButton")"#).unwrap();
    assert_eq!(
        (
            s.eval::<i64>("return clicked").unwrap(),
            s.eval::<i64>("return othered").unwrap()
        ),
        (2, 1),
        "the RightButton key took precedence over the plain clickbutton"
    );
}

/// The whole secure-handler family resolves, so `CreateFrame` with any of them does not raise.
/// The list is what the corpus names plus the siblings of the same family, since an addon reaching
/// for one of these reaches for the others.
#[test]
fn every_secure_handler_template_resolves() {
    let s = harness();
    for t in [
        "SecureHandlerBaseTemplate",
        "SecureHandlerShowHideTemplate",
        "SecureHandlerAttributeTemplate",
        "SecureHandlerClickTemplate",
        "SecureHandlerStateTemplate",
        "SecureHandlerEnterLeaveTemplate",
        "SecureHandlerDragTemplate",
        "SecureHandlerMouseUpDownTemplate",
    ] {
        s.run(&format!(r#"h = CreateFrame("Frame", nil, nil, "{t}")"#))
            .unwrap_or_else(|e| panic!("{t}: {e}"));
    }
}

//! The **modern** nameplate contract, the one this install's pfUI is written against exclusively:
//! the slot-bound `nameplate<N>` / `nameplate<N>target` unit tokens and the three `NAME_PLATE_*`
//! events. `script/tests/nameplate.rs` pins the 1.12 widget ABI beside it; this file pins what
//! `pfUI/modules/nameplates.lua` actually consumes.
//!
//! Every idiom here is copied from that module, by line:
//! - `:498-500` registers all three events and nothing else — there is no `WorldFrame` child scan
//!   in the file at all, so these events are the module's only way in.
//! - `:578-583` `NAME_PLATE_CREATED`, `arg1` the plate *frame*, guarded by `registry[arg1]`, so the
//!   frame has to be one stable Lua object per pool slot.
//! - `:585-606` `NAME_PLATE_UNIT_ADDED`, `arg1` a token: `C_NamePlate.GetNamePlateForUnit(arg1)`,
//!   then `UnitGUID(arg1)`, then `plate.nameplate.unit = arg1` — the token is cached and read for
//!   the whole life of the plate, which is what makes slot stability load-bearing rather than
//!   cosmetic.
//! - `:608-622` `NAME_PLATE_UNIT_REMOVED`, with the comment "UnitGUID still resolves inside the
//!   handler (the slot is freed after dispatch returns)".

use crate::script::{PlateFeed, PlateGeometry, PlateState, UiScript, UnitState};

/// Layout numbers; nothing in this file reads one.
const GEOMETRY: PlateGeometry = PlateGeometry {
    width: 110.0,
    height: 36.0,
    bar_off_x: 4.0,
    bar_off_y: 4.0,
    bar_width: 102.0,
    bar_height: 10.0,
    level_off_x: 4.0,
    level_off_y: 4.0,
    skull_size: 14.0,
    raid_size: 20.0,
    name_height: 10.0,
    level_height: 9.0,
    shadow_offset: 1.0,
};

/// A plate and the snapshot its token answers from, both naming `guid`.
fn feed(guid: u64, name: &str) -> PlateFeed {
    PlateFeed {
        state: PlateState {
            key: guid,
            top_centre: (500.0, 400.0),
            health: 50.0,
            max_health: 100.0,
            bar_colour: [1.0, 0.0, 0.0],
            name: name.to_string(),
            level: Some(60),
            skull: false,
            level_colour: [1.0, 1.0, 1.0],
            raid_icon: None,
            alpha: 1.0,
            lit: false,
            hovered: false,
        },
        unit: unit(guid, name),
        unit_target: None,
    }
}

fn unit(guid: u64, name: &str) -> UnitState {
    UnitState {
        exists: true,
        has_object: true,
        guid,
        name: Some(name.to_string()),
        health: 50,
        max_health: 100,
        level: 60,
        ..Default::default()
    }
}

/// A VM with a `WorldFrame` and a frame that records every plate event, registered *before* the
/// first sync, as an addon loaded at `ADDON_LOADED` is.
fn vm() -> UiScript {
    let mut s = UiScript::new().unwrap();
    s.set_screen_size(1024.0, 768.0);
    s.run(r#"WorldFrame = CreateFrame("WorldFrame", "WorldFrame") WorldFrame:SetAllPoints()"#)
        .unwrap();
    s.resolve();
    // `log` records one line per event. The created arm branches first because `arg1` is a frame
    // there and concatenating a table raises — which is itself the shape assertion.
    s.run(
        r#"
        log = {}
        registry = {}
        createdFrames = {}
        plates = CreateFrame("Frame")
        plates:RegisterEvent("NAME_PLATE_CREATED")
        plates:RegisterEvent("NAME_PLATE_UNIT_ADDED")
        plates:RegisterEvent("NAME_PLATE_UNIT_REMOVED")
        plates:SetScript("OnEvent", function()
            if event == "NAME_PLATE_CREATED" then
                if registry[arg1] then
                    table.insert(log, "CREATED-AGAIN")
                else
                    registry[arg1] = true
                    table.insert(createdFrames, arg1)
                    table.insert(log, "CREATED " .. arg1:GetObjectType())
                end
                return
            end
            -- Both token events: what pfUI reads first, recorded as it reads it.
            local plate = C_NamePlate.GetNamePlateForUnit(arg1)
            local guid = UnitGUID(arg1)
            table.insert(log, event .. " " .. arg1
                .. " plate=" .. (plate and "yes" or "no")
                .. " name=" .. (UnitName(arg1) or "nil")
                .. " guid=" .. (guid or "nil"))
        end)
    "#,
    )
    .unwrap();
    s
}

/// Drive one app frame.
fn drive(s: &mut UiScript, feeds: &[PlateFeed]) {
    s.sync_nameplates(GEOMETRY, feeds);
    s.resolve();
}

/// The recorded event log, drained.
fn log(s: &mut UiScript) -> Vec<String> {
    let out = s.eval::<Vec<String>>("return log").unwrap();
    s.run("log = {}").unwrap();
    out
}

const WOLF: u64 = 0x1111_0000_0000_0001;
const BEAR: u64 = 0x1111_0000_0000_0002;
const BOAR: u64 = 0x1111_0000_0000_0003;
const CRAB: u64 = 0x1111_0000_0000_0004;

/// The property the whole feature rests on: a token is bound to a *slot*, and a unit holds its
/// slot for the life of its plate. Plates appearing and disappearing around a surviving unit must
/// not shuffle that unit's token — pfUI caches `plate.nameplate.unit = arg1` once, at
/// `NAME_PLATE_UNIT_ADDED`, and reads it every tick after, so a token that silently renamed itself
/// would make the plate draw a different unit with no event to say so.
#[test]
fn a_unit_keeps_its_nameplate_token_for_the_whole_life_of_its_plate() {
    let mut s = vm();
    let token_of = |s: &mut UiScript, guid: u64, name: &str| -> Option<String> {
        // Which token names this unit, asked the way an addon would: by its name, over the 1..40
        // the token space can reach.
        let token = crate::script::guid_token(guid);
        s.eval::<Option<String>>(&format!(
            r#"for i = 1, 40 do
                   local t = "nameplate" .. i
                   if UnitExists(t) and UnitGUID(t) == "{token}" then
                       if UnitName(t) ~= "{name}" then return "WRONG-NAME:" .. t end
                       return t
                   end
               end
               return nil"#
        ))
        .unwrap()
    };

    drive(
        &mut s,
        &[feed(WOLF, "Wolf"), feed(BEAR, "Bear"), feed(BOAR, "Boar")],
    );
    let (w, b, o) = (
        token_of(&mut s, WOLF, "Wolf"),
        token_of(&mut s, BEAR, "Bear"),
        token_of(&mut s, BOAR, "Boar"),
    );
    assert_eq!(
        (w.as_deref(), b.as_deref(), o.as_deref()),
        (Some("nameplate1"), Some("nameplate2"), Some("nameplate3")),
        "three arrivals claim the three lowest slots in arrival order"
    );

    // The middle plate leaves. Its neighbours must not move — this is exactly the case
    // `NamePlates::live`'s dense rank gets wrong, where Boar would become `nameplate2`.
    drive(&mut s, &[feed(WOLF, "Wolf"), feed(BOAR, "Boar")]);
    assert_eq!(
        token_of(&mut s, WOLF, "Wolf").as_deref(),
        Some("nameplate1")
    );
    assert_eq!(
        token_of(&mut s, BOAR, "Boar").as_deref(),
        Some("nameplate3"),
        "Boar keeps slot 3 across the death of an EARLIER plate; a dense rank would say 2"
    );
    assert_eq!(
        token_of(&mut s, BEAR, "Bear"),
        None,
        "the departed unit's token is gone, not left naming a stale snapshot"
    );
    assert!(
        !s.eval::<bool>(r#"return UnitExists("nameplate2") and true or false"#)
            .unwrap(),
        "slot 2 is free and names nothing, rather than still naming Bear"
    );

    // A fourth unit arrives: it takes the freed slot 2, and the two survivors still do not move.
    drive(
        &mut s,
        &[feed(WOLF, "Wolf"), feed(BOAR, "Boar"), feed(CRAB, "Crab")],
    );
    assert_eq!(
        (
            token_of(&mut s, WOLF, "Wolf").as_deref(),
            token_of(&mut s, BOAR, "Boar").as_deref(),
            token_of(&mut s, CRAB, "Crab").as_deref(),
        ),
        (Some("nameplate1"), Some("nameplate3"), Some("nameplate2")),
        "a freed slot is reused, and reuse does not renumber the plates that stayed"
    );

    // And the whole set turning over at once does not renumber the one survivor.
    drive(&mut s, &[feed(BOAR, "Boar")]);
    drive(&mut s, &[feed(BOAR, "Boar"), feed(BEAR, "Bear")]);
    assert_eq!(
        token_of(&mut s, BOAR, "Boar").as_deref(),
        Some("nameplate3"),
        "Boar has now outlived every other plate twice and is still nameplate3"
    );
}

/// The three edges, in the order the consumer needs them: `NAME_PLATE_CREATED` carries the plate
/// frame and fires once per pool slot ever built; `NAME_PLATE_UNIT_ADDED` carries the token and
/// fires once per claim, *after* the created event for a frame that is new; `NAME_PLATE_UNIT_
/// REMOVED` carries the token and fires on departure.
#[test]
fn the_three_plate_events_fire_once_each_on_their_own_edge() {
    let mut s = vm();
    drive(&mut s, &[feed(WOLF, "Wolf")]);
    assert_eq!(
        log(&mut s),
        vec![
            // Created first: pfUI's added-handler is a no-op until `plate.nameplate` exists, and
            // that field is what its created-handler installs (`nameplates.lua:589`).
            "CREATED Button".to_string(),
            "NAME_PLATE_UNIT_ADDED nameplate1 plate=yes name=Wolf guid=0x1111000000000001"
                .to_string(),
        ],
        "arg1 is the plate frame on created and the token on added, and the token already \
         resolves to the right unit AND its plate by the time the added handler runs"
    );

    // A standing plate is not an edge: no event while nothing changes.
    drive(&mut s, &[feed(WOLF, "Wolf")]);
    drive(&mut s, &[feed(WOLF, "Wolf")]);
    assert!(
        log(&mut s).is_empty(),
        "a plate that merely moved and lost health raises no plate event"
    );

    // A second unit: a second pool slot, so a second created, then its added.
    drive(&mut s, &[feed(WOLF, "Wolf"), feed(BEAR, "Bear")]);
    assert_eq!(
        log(&mut s),
        vec![
            "CREATED Button".to_string(),
            "NAME_PLATE_UNIT_ADDED nameplate2 plate=yes name=Bear guid=0x1111000000000002"
                .to_string(),
        ]
    );

    // Bear leaves and a third unit arrives in the same tick. Removed comes first, and the pool
    // slot it hands back is reused by Boar with no second created — pfUI's `registry[arg1]` guard
    // would log `CREATED-AGAIN` if the frame were a different Lua object the second time.
    drive(&mut s, &[feed(WOLF, "Wolf"), feed(BOAR, "Boar")]);
    assert_eq!(
        log(&mut s),
        vec![
            "NAME_PLATE_UNIT_REMOVED nameplate2 plate=yes name=Bear guid=0x1111000000000002"
                .to_string(),
            "NAME_PLATE_UNIT_ADDED nameplate2 plate=yes name=Boar guid=0x1111000000000003"
                .to_string(),
        ],
        "the departure is dispatched before the arrival that reuses its slot, and no plate frame \
         is created twice"
    );
}

/// pfUI's removal handler reads `C_NamePlate.GetNamePlateForUnit(arg1)` and `UnitGUID(arg1)` and
/// its own comment states it depends on both still answering — it uses them to drop the plate from
/// its visible set and to clear the per-GUID debuff, threat, cast and colour caches
/// (`nameplates.lua:608-622`). A nil plate there leaks that plate into pfUI's visible set for the
/// rest of the session, with no event left to take it out.
#[test]
fn the_removal_event_still_finds_both_the_departing_unit_and_its_plate() {
    let mut s = vm();
    drive(&mut s, &[feed(WOLF, "Wolf")]);
    log(&mut s);
    drive(&mut s, &[]);
    assert_eq!(
        log(&mut s),
        vec![
            "NAME_PLATE_UNIT_REMOVED nameplate1 plate=yes name=Wolf guid=0x1111000000000001"
                .to_string()
        ]
    );
    // Only after the dispatch is the token gone.
    assert!(!s
        .eval::<bool>(r#"return UnitExists("nameplate1") and true or false"#)
        .unwrap());
}

/// Turning nameplates off is 40 departures, not an amnesia: every live token gets its removal, so
/// an addon's per-plate caches empty the way they do for one unit walking away.
#[test]
fn retiring_every_plate_sends_one_removal_per_live_token() {
    let mut s = vm();
    drive(&mut s, &[feed(WOLF, "Wolf"), feed(BEAR, "Bear")]);
    log(&mut s);
    s.retire_nameplates();
    s.resolve();
    let lines = log(&mut s);
    assert_eq!(lines.len(), 2, "one removal each: {lines:?}");
    assert!(lines
        .iter()
        .all(|l| l.starts_with("NAME_PLATE_UNIT_REMOVED") && l.contains("plate=yes")));
    assert!(!s
        .eval::<bool>(
            r#"return (UnitExists("nameplate1") or UnitExists("nameplate2")) and true or false"#
        )
        .unwrap());
}

/// `C_NamePlate.GetNamePlateForUnit` over the token it just handed out is the whole of pfUI's
/// styling path: it has to come back as the same frame the `WorldFrame` child walk finds, because
/// pfUI parents its overlay to it and reads its regions positionally.
#[test]
fn get_name_plate_for_unit_answers_a_plate_tokens_own_worldframe_child() {
    let mut s = vm();
    drive(&mut s, &[feed(WOLF, "Wolf"), feed(BEAR, "Bear")]);
    assert!(s
        .eval::<bool>(
            r#"local a, b = WorldFrame:GetChildren()
               return C_NamePlate.GetNamePlateForUnit("nameplate1") == a
                  and C_NamePlate.GetNamePlateForUnit("nameplate2") == b"#
        )
        .unwrap());
    // And by GUID and by any other token naming the same unit: one frame, three ways in.
    assert!(s
        .eval::<bool>(
            r#"return C_NamePlate.GetNamePlateForUnit("nameplate1")
                   == C_NamePlate.GetNamePlateForGUID(UnitGUID("nameplate1"))"#
        )
        .unwrap());
    // A free slot's token names nothing and so has no plate — nil, never another slot's.
    assert!(s
        .eval::<bool>(r#"return C_NamePlate.GetNamePlateForUnit("nameplate7") == nil"#)
        .unwrap());
}

/// `nameplate<N>target`, the hop pfUI's aggro scanner walks: it calls `UnitExists(t)`,
/// `UnitIsUnit(t, unit)` and `UnitCanAttack(u, unit)` over every `nameplate<N>`/`<N>target` pair in
/// its `pfValidUnits` table (`api/unitframes.lua:186`), which is how a nameplate drives the
/// aggro glow on a unit frame.
#[test]
fn a_plate_tokens_target_names_the_unit_that_plate_unit_is_targeting() {
    let mut s = vm();
    let mut wolf = feed(WOLF, "Wolf");
    wolf.unit_target = Some(unit(CRAB, "Crab"));
    drive(&mut s, &[wolf, feed(BEAR, "Bear")]);

    assert!(s
        .eval::<bool>(
            r#"return UnitExists("nameplate1target") and UnitName("nameplate1target") == "Crab""#
        )
        .unwrap());
    assert!(
        s.eval::<bool>(r#"return UnitGUID("nameplate1target") == "0x1111000000000004""#)
            .unwrap(),
        "it names the targeted unit, not the plate unit"
    );
    assert!(
        !s.eval::<bool>(r#"return UnitExists("nameplate2target") and true or false"#)
            .unwrap(),
        "a plate unit targeting nothing has a target token naming nothing, not naming itself"
    );
    // The pair moves together: the target token clears with its plate.
    drive(&mut s, &[]);
    assert!(!s
        .eval::<bool>(r#"return UnitExists("nameplate1target") and true or false"#)
        .unwrap());
}

/// Prefer absent over wrong, the rule the whole token space is built under: a plate whose unit the
/// app could not snapshot names *nothing*. `UnitExists` answering true for a token with no GUID, no
/// name and no health is a wrong answer no caller can detect, and a zero GUID would additionally
/// make `Model::unit`'s raw-GUID fallback resolve `"0x0000000000000000"` to it.
#[test]
fn a_plate_with_no_unit_snapshot_names_nothing_rather_than_a_blank_unit() {
    let mut s = vm();
    let widget_only: PlateFeed = feed(WOLF, "Wolf").state.into();
    drive(&mut s, &[widget_only]);
    assert!(
        !s.eval::<bool>(r#"return UnitExists("nameplate1") and true or false"#)
            .unwrap(),
        "the plate is up, but its token names no unit"
    );
    assert!(
        s.eval::<bool>(r#"return UnitGUID("0x0000000000000000") == nil"#)
            .unwrap(),
        "and the zero GUID resolves to nothing, so the raw-GUID grammar cannot reach it"
    );
    // The widget half still ran: this is a real plate, just one with no token.
    assert_eq!(
        s.eval::<i64>("return WorldFrame:GetNumChildren()").unwrap(),
        1
    );
}

/// The tokens are the VM's, so a rebuilt VM starts from an empty slot space and re-announces every
/// plate — the same thing a `/reload` does to every other feed here. An addon that reloaded with
/// 20 plates on screen gets 20 fresh `NAME_PLATE_CREATED`/`_ADDED` pairs, which is what it needs:
/// its own registry died with the old VM.
#[test]
fn a_rebuilt_vm_re_announces_every_plate_from_slot_one() {
    let mut s = vm();
    drive(&mut s, &[feed(WOLF, "Wolf"), feed(BEAR, "Bear")]);
    drive(&mut s, &[feed(BEAR, "Bear")]);
    assert!(s
        .eval::<bool>(r#"return UnitGUID("nameplate2") == "0x1111000000000002""#)
        .unwrap());

    let mut fresh = vm();
    drive(&mut fresh, &[feed(BEAR, "Bear")]);
    assert!(
        fresh
            .eval::<bool>(r#"return UnitGUID("nameplate1") == "0x1111000000000002""#)
            .unwrap(),
        "the surviving unit is slot 1 in the new VM: slot identity does not outlive the VM that \
         announced it"
    );
    assert_eq!(
        log(&mut fresh),
        vec![
            "CREATED Button".to_string(),
            "NAME_PLATE_UNIT_ADDED nameplate1 plate=yes name=Bear guid=0x1111000000000002"
                .to_string(),
        ]
    );
}

/// `NAME_PLATE_CREATED`'s `arg1` is the plate itself — the *same* Lua object the `WorldFrame` child
/// walk finds and the same one `GetNamePlateForUnit` later hands back. pfUI parents its whole
/// overlay to `arg1` (`nameplates.lua:762`) and then re-finds the plate by token on every
/// `NAME_PLATE_UNIT_ADDED`; if those two were different tables the overlay would be built on one
/// and styled through the other, and `registry[arg1]` would never match, so a second overlay would
/// be built per plate per announcement.
#[test]
fn the_created_events_frame_is_the_very_object_both_other_paths_hand_back() {
    let mut s = vm();
    drive(&mut s, &[feed(WOLF, "Wolf"), feed(BEAR, "Bear")]);
    assert!(
        s.eval::<bool>(
            r#"local a, b = WorldFrame:GetChildren()
               return table.getn(createdFrames) == 2
                  and createdFrames[1] == a and createdFrames[2] == b
                  and createdFrames[1] == C_NamePlate.GetNamePlateForUnit("nameplate1")
                  and createdFrames[2] == C_NamePlate.GetNamePlateForUnit("nameplate2")"#
        )
        .unwrap(),
        "the created frame, the WorldFrame child and the token lookup are one table"
    );
    // The overlay an addon hangs off `arg1` is still reachable through the token next frame — the
    // whole point of the identity.
    s.run("createdFrames[1].pfOverlay = CreateFrame(\"Frame\", nil, createdFrames[1])")
        .unwrap();
    drive(&mut s, &[feed(WOLF, "Wolf"), feed(BEAR, "Bear")]);
    assert!(s
        .eval::<bool>(r#"return C_NamePlate.GetNamePlateForUnit("nameplate1").pfOverlay ~= nil"#)
        .unwrap());
}

/// The end-to-end shape check the addon harness cannot make, because that harness drives no world
/// and so produces no plate: **pfUI's own `OnCreate` body, transcribed**
/// (`modules/nameplates.lua:756-897`), run on the very frame `NAME_PLATE_CREATED` handed over.
///
/// Every line here is one the module really executes, in its order, and each is a separate way the
/// handover could be wrong: a frame with no health-bar child, regions in the wrong order or of the
/// wrong type, a `HookScript` target that is not a StatusBar, a raid icon that cannot be
/// reparented. The one deliberate omission is pfUI's own media and config tables, which are not
/// this layer's contract.
#[test]
fn pfuis_own_oncreate_body_runs_on_the_frame_the_created_event_hands_it() {
    let mut s = vm();
    s.run(
        r#"
        -- The real session's root frame, which `:788`'s `SetScale(UIParent:GetScale())` needs;
        -- FrameXML makes it, this fixture's bare VM does not.
        UIParent = CreateFrame("Frame", "UIParent")
        UIParent:SetAllPoints()

        -- `modules/nameplates.lua:271` verbatim: pfUI blanks the engine art rather than hiding it.
        local function DisableObject(object)
          if not object then return end
          if not object.GetObjectType then return end
          local otype = object:GetObjectType()
          if otype == "Texture" then
            object:SetTexture("")
            object:SetTexCoord(0, 0, 0, 0)
          elseif otype == "FontString" then
            object:SetWidth(0.001)
          elseif otype == "StatusBar" then
            object:SetStatusBarTexture("")
          end
        end

        platecount = 0
        valueChanged = 0
        OnCreate = function(frame)
          local parent = frame
          platecount = platecount + 1
          local nameplate = CreateFrame("Button", "pfNamePlate" .. platecount, parent)
          nameplate:EnableMouse(0)
          nameplate.parent = parent
          nameplate.original = {}

          -- `:770`: the plate's children, positionally. 1.12 has one (the health bar); pfUI reads
          -- two and `DisableObject` tolerates the nil second, which is the whole reason it opens
          -- with `if not object then return end`.
          nameplate.original.healthbar, nameplate.original.castbar = parent:GetChildren()
          DisableObject(nameplate.original.healthbar)
          DisableObject(nameplate.original.castbar)

          -- `:774`: the six regions, in creation order, by position.
          local NAMEPLATE_OBJECTORDER = { "border", "glow", "name", "level", "levelicon", "raidicon" }
          for i, object in pairs({parent:GetRegions()}) do
            if NAMEPLATE_OBJECTORDER[i] and NAMEPLATE_OBJECTORDER[i] == "raidicon" then
              nameplate[NAMEPLATE_OBJECTORDER[i]] = object
            elseif NAMEPLATE_OBJECTORDER[i] then
              nameplate.original[NAMEPLATE_OBJECTORDER[i]] = object
              DisableObject(object)
            else
              DisableObject(object)
            end
          end

          -- `:785`: the bar's engine writes are pfUI's health signal.
          nameplate.original.healthbar:HookScript("OnValueChanged", function()
            valueChanged = valueChanged + 1
          end)

          nameplate:SetScale(UIParent:GetScale())
          nameplate.health = CreateFrame("StatusBar", nil, nameplate)
          nameplate.health:SetFrameLevel(4)
          nameplate.name = nameplate:CreateFontString(nil, "OVERLAY")
          nameplate.name:SetPoint("TOP", nameplate, "TOP", 0, 0)

          -- `:814`: the raid icon is the one engine region pfUI keeps, reparented onto a frame of
          -- its own so it draws above the overlay.
          nameplate.raidiconframe = CreateFrame("Frame", nil, nameplate)
          nameplate.raidiconframe:SetFrameLevel(10)
          nameplate.raidiconframe:SetAllPoints(nameplate)
          nameplate.raidicon:SetParent(nameplate.raidiconframe)
          nameplate.raidicon:SetDrawLayer("OVERLAY", 7)

          parent.nameplate = nameplate
          -- `:895`: pfUI drives every plate from one central loop, so it clears the engine's.
          parent:SetScript("OnUpdate", nil)
        end

        plates:SetScript("OnEvent", function()
          if event == "NAME_PLATE_CREATED" then
            OnCreate(arg1)
            return
          end
          if event == "NAME_PLATE_UNIT_ADDED" then
            -- `:588`, exactly: find the plate by token, then key its caches off the GUID.
            local plate = C_NamePlate.GetNamePlateForUnit(arg1)
            if plate and plate.nameplate then
              plate.nameplate.cachedGuid = UnitGUID(arg1)
              plate.nameplate.unit = arg1
              styled = (styled or 0) + 1
            end
          end
        end)
    "#,
    )
    .unwrap();

    drive(&mut s, &[feed(WOLF, "Wolf"), feed(BEAR, "Bear")]);
    s.resolve();

    // First, because every later assertion reads state a raised handler would simply not have
    // written, and "the overlay count is 0" is a far worse report than the raise itself.
    assert_eq!(
        s.errors(),
        Vec::<String>::new(),
        "no handler raised: pfUI's OnCreate reads the plate's children and regions positionally, \
         so a wrong shape shows up here as a Lua error and nowhere else"
    );
    assert_eq!(
        s.eval::<i64>("return platecount").unwrap(),
        2,
        "pfUI built one overlay per plate — its OnCreate ran to the end on both, so none of the \
         positional reads above raised"
    );
    assert_eq!(
        s.eval::<i64>("return styled or 0").unwrap(),
        2,
        "and its added-handler found `plate.nameplate` on both, which is the gate the whole \
         module hangs on (`nameplates.lua:589`)"
    );
    assert!(
        s.eval::<bool>(
            r#"local plate = C_NamePlate.GetNamePlateForUnit("nameplate1")
               local np = plate.nameplate
               -- The blanked border no longer reads its engine path. `SetTexture("")` leaves
               -- `GetTexture()` nil here rather than `""`; pfUI never reads it back, so the
               -- property worth pinning is that the engine art is gone, not which falsy it is.
               local border = np.original.border:GetTexture()
               return np.unit == "nameplate1"
                  and np.cachedGuid == "0x1111000000000001"
                  and (border == nil or border == "")
                  and np.raidicon:GetParent() == np.raidiconframe"#
        )
        .unwrap(),
        "the token it cached names its own unit, the engine border is blanked, and the raid icon \
         moved onto pfUI's own frame"
    );
    // The health hook fires from the engine's own bar write, which is how pfUI learns a plate's
    // health moved without polling (`nameplates.lua:393`).
    let before = s.eval::<i64>("return valueChanged").unwrap();
    let mut hurt = feed(WOLF, "Wolf");
    hurt.state.health = 10.0;
    drive(&mut s, &[hurt, feed(BEAR, "Bear")]);
    assert!(
        s.eval::<i64>("return valueChanged").unwrap() > before,
        "the hooked OnValueChanged fired for the damaged plate"
    );

    // And the departure reaches pfUI with the plate still in hand, so it can clear its caches.
    s.run(
        r#"plates:SetScript("OnEvent", function()
               if event == "NAME_PLATE_UNIT_REMOVED" then
                   local plate = C_NamePlate.GetNamePlateForUnit(arg1)
                   cleared = plate and plate.nameplate and plate.nameplate.cachedGuid or nil
                   if plate and plate.nameplate then plate.nameplate.cachedGuid = nil end
               end
           end)"#,
    )
    .unwrap();
    drive(&mut s, &[feed(BEAR, "Bear")]);
    assert_eq!(
        s.eval::<Option<String>>("return cleared")
            .unwrap()
            .as_deref(),
        Some("0x1111000000000001"),
        "pfUI's removal handler reached the departing plate's own cached GUID and dropped it — \
         with a nil plate there, that cache would leak for the session"
    );
}

/// `plate.namePlateUnitToken`: the field every later-era plate addon reads to get from a frame
/// back to its unit (`plate.namePlateUnitToken or plate.UnitFrame.unit`, six sites in Cinematic
/// alone). Live by the time `NAME_PLATE_UNIT_ADDED` runs and gone once `_REMOVED` has, so a
/// handler for either reads the field the event is about; and a plate walked out of
/// `GetNamePlates()` carries it too, which is the call an addon that fades plates actually makes.
#[test]
fn a_plate_carries_the_unit_token_its_event_names() {
    let mut s = vm();
    drive(&mut s, &[feed(WOLF, "Wolf")]);
    assert_eq!(
        s.eval::<String>(
            r#"local p = C_NamePlate.GetNamePlates()[1]
               return tostring(p.namePlateUnitToken) .. "/" .. tostring(UnitName(p.namePlateUnitToken))"#
        )
        .unwrap(),
        "nameplate1/Wolf",
        "the walked plate names its own unit"
    );

    // The field is the event's own token while the added handler runs: recorded there, not after.
    s.run(
        r#"seen = nil
           watch = CreateFrame("Frame")
           watch:RegisterEvent("NAME_PLATE_UNIT_ADDED")
           watch:RegisterEvent("NAME_PLATE_UNIT_REMOVED")
           watch:SetScript("OnEvent", function()
               local plate = C_NamePlate.GetNamePlateForUnit(arg1)
               seen = event .. ":" .. tostring(plate and plate.namePlateUnitToken)
           end)"#,
    )
    .unwrap();
    drive(&mut s, &[feed(WOLF, "Wolf"), feed(BEAR, "Bear")]);
    assert_eq!(
        s.eval::<String>("return tostring(seen)").unwrap(),
        "NAME_PLATE_UNIT_ADDED:nameplate2",
        "set before the added event, not after it"
    );

    // Everything leaves: the field goes with the unit, so a pooled frame reused for the next unit
    // cannot answer the departed one's token.
    let frames = s.eval::<i64>("return table.getn(createdFrames)").unwrap();
    drive(&mut s, &[]);
    assert_eq!(
        s.eval::<String>("return tostring(createdFrames[1].namePlateUnitToken)")
            .unwrap(),
        "nil",
        "cleared once the plate's unit is gone"
    );
    assert_eq!(
        frames, 2,
        "two pooled frames, both of which outlive their units"
    );
}

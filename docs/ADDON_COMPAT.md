# Addon compat — SuperWoW / nampower / UnitXP_SP3 / ClassicAPI / VanillaUtils / VanillaHelpers

This fork has no `WoW.exe` and no DLL injection, so the six client-extension DLLs an OctoWoW install
ships beside the real client (`SuperWoWhook.dll`, `nampower.dll`, `UnitXP_SP3.dll`, `ClassicAPI.dll`,
`VanillaUtils.dll`, `VanillaHelpers.dll`) cannot be loaded. This tracks porting their features —
both the Lua API addons feature-detect and the direct client behaviour changes that aren't
addon-mediated — natively into benilla's own engine and Lua VM, always on, so addons written against
them behave the same here. Every row below is therefore intentionally "beyond 1.12.1" in
`scripts/api-coverage.sh`'s report; that script's "beyond" bucket is expected to be large because of
this file, not a regression.

Status: `todo` not started · `partial` some functions/behaviours land, not all · `done` complete for
what we could confirm. Confidence: `confirmed` from the tool's own public source/docs ·
`inferred` from exported-symbol names and/or related addon call sites, not a confirmed source —
these need checking against real OctoWoW addon behaviour in play, and ideally the OctoWoW team's own
source if this bundle is theirs.

Detection globals/flags flip to "present" only once that tool's functions are actually implemented —
never ahead of the functions themselves, so a feature-detecting addon doesn't find a flag with
nothing behind it.

## SuperWoW — confirmed (public wiki, `balakethelock/SuperWoW`)

| Area | Status | Notes |
|---|---|---|
| Detection (`SUPERWOW_STRING`, `SUPERWOW_VERSION`) | done | `script/compat/superwow.rs`; registered as an intentional beyond-1.12 exception in `script/tests/reference_surface.rs` |
| Unit-id grammar (`owner`, `mark1..8`, raw GUID as unit id) | done | `Model::unit` (`script/model.rs`) plus `superwow_token_recognised` (`script/unit/mod.rs`) gating it past the reference's own token-shape check. GUID scope is currently whatever's reachable by a named token this tick (party/raid/target/mouseover/pet/npc), not every loaded object — SuperWoW's own wider reach needs a per-tick GUID-indexed push from `benilla-app`, not yet built |
| `UnitExists` + GUID | done | second return only when a GUID resolves (`script/unit/bindings.rs`); 16-hex-digit opaque token, round-trips through the grammar above. Exact byte format SuperWoW itself uses is undocumented publicly — ours only needs to agree with itself |
| `UnitBuff`/`UnitDebuff` + id, `GetPlayerBuffID` | done | `script/aura/mod.rs`'s `returns_1121` (+ spell id), `script/aura/player_buff.rs` |
| `CastSpellByName(name [, "unit"])` | **done, both forms** | `"CLICK"` queues a separate `mouseover_spell_casts`, drained in `ui_spellbook.rs`'s `drain_spell_casts` straight at `"mouseover"`, bypassing the player's own selection. **And `arg2` as a unit, which this row used to call unbuildable** — "no name-to-unit index exists here, only tokens". The DLL's own usage string says `"unit"`, i.e. a unit **id**, which is what every real call site passes and what `Model::unit` already resolves (a token, a GUID, `markN`, an `owner`). It used to fall through to the ordinary queue, which casts at the player's **own selection**: a silent wrong target at six sites in grom's corpus — pfUI's `/castfocus` (`modules/focus.lua:78`, a GUID) and `/castmouseover` (`modules/mouseover.lua:22`, a token), Decursive's cure-at-guid (`Decursive.lua:2735`), BigWigs' spell requests, two BigWigs encounter scripts. Each asked for a unit and got whatever was targeted. The stock meaning of `arg2` (`onSelf`, truthy) keeps it: only a **string that resolves to a live unit** takes the new path, so `CastSpellByName(spell, 1)` is unchanged and a string naming nothing live falls through rather than dropping the cast |
| `LootSlot` force-loot arg | done | `script/loot.rs`; truthy (Lua truthiness, e.g. `1`) routes to the take queue instead of the confirm queue |
| `SetRaidTarget` `"local"` arg | done | `PartyRequest::SetRaidTarget.local` (`script/party.rs`); the live drain (`ui_party/feed.rs`) applies to `GroupState` directly instead of sending `CMSG`/`MSG_RAID_TARGET_UPDATE` |
| Nameplate `frame:GetName(1)` → GUID | done | `script/object/frame_state.rs`'s shared `GetName`, `NamePlates::guid_for_frame` (`script/nameplate.rs`) |
| `GetWeaponEnchantID` | **done** | the one thing `GetWeaponEnchantInfo` cannot say: the reference reads that very dword as its gate (`0x4c97f8`, nonzero, no DBC lookup) and then reports only that there *was* an enchant, so on the stock surface nothing can tell Windfury from Rockbiter or a shaman's imbue from a rogue's poison. The id was already in hand app-side and discarded — `ui_char.rs`'s `weapon_enchant` used it as a `?` gate — so this was one field on the snapshot. Two returns, main hand then off hand, which is the order its six-value sibling already answers in; the shape is a reading, since upstream publishes no usage string for it and nothing in the corpus calls it. A test asserts the two functions cannot disagree about *which* hands are enchanted |
| `GetWeaponEnchantInfo([unit])`'s unit argument | todo, blocked | the extension that takes a **unit** still needs per-unit weapon-enchant tracking; today only `"player"`'s is fed at all |
| `GetContainerItemInfo` charges (negative stack count) | todo, blocked | the raw signed field exists (`ObjectFields::item_spell_charges`, benilla-protocol), but nothing in `benilla-formats`' item template says *which* of an item's five spell-trigger slots (if any) is a consumable charge rather than an equip/proc effect — exposing it without that would be a guess, not a port |
| New functions (`SpellInfo`, `TrackUnit`/`UntrackUnit`, `SetMouseoverUnit`, `Clickthrough`, `SetAutoloot`, `UnitNameplate`, `CanLootUnit`, `CombatLogAdd`, Import/Export/AppendText, map/world coord conversions, `IsSwimming`/`IsMounted`/`IsIndoors`/`GetSpeed`, mail and quest-link getters) | **superseded: every one of them is built** | this row used to read "todo, blocked — each needs new app-side state, not a binding tweak", and three of its four stated blockers turned out to be wrong. The self-movement snapshot it asked for **already existed** (`SelfMovement`, built for ClassicAPI's `State` namespace), and the three posture getters are SuperWoW's own spelling — `IsIndoors`, capital-I, not the lowercase `isIndoors` this row guessed at — so they were live before the row was written. `CanLootUnit` needed no feed at all: `UnitState` already carried `dead` and raw `dynamic_flags`. `UnitNameplate` was one line over a lookup ClassicAPI's `C_NamePlate` had already built. Only `GetSpeed` really did need a new field, and `net::current_speed` already computed the number. The row is kept rather than deleted because that pattern — a "needs a feed" verdict answered by data the tree already had — is the expensive mistake this file exists to record. Each name's own row, with what it is measured from, is in the DLL-manifest section below |
| `Clickthrough([0|1])` | **done** | the world pick skips a dead unit holding no loot for us while this is set, so a click lands on whatever is behind it — SuperAPI's own description is "click through corpses to loot corpses underneath them", the pile after an AoE pull. The test is `CanLootUnit`'s own, negated (`hover.rs`'s `clickthrough_skips`), so "lootless" means one thing to that verb, to this pick and to the loot sparkle; and because the bit is per-viewer on the server, a corpse somebody else may loot is lootless *to us*, which is exactly the pile the feature is for. A **living** unit is never skipped whatever its flags — that would make mobs unclickable. The flag is mirrored out of the VM once a frame (`target::ClickthroughCorpses`) rather than read in the pick, which is a `SystemParam` with no reach into the script; a one-frame lag on a preference set once is immaterial |
| `UnitPosition(unitid)`, `CursorPosition()` | done | `UnitState.position` (`script/unit/mod.rs`), fed by `Transform` from `ui_unit.rs`'s `feed_units` (player/target/targettarget/npc) and `ui_tooltip.rs`'s `drive_mouseover_tooltip` (mouseover); functions in `compat/superwow.rs`. Party/raid/pet aren't wired (their own `snapshot()` call sites in `ui_party/feed.rs`/`ui_pet/unit.rs` pass `None` — each needs its own `Entity`→`Transform` lookup threaded through, not attempted this pass). Reading `Transform` broadly past the usual one-frame-stale tolerance raised `game_plugins.rs`'s `UPDATE_ACTIONABLE_CEILING` by 30 (cited there) — `Transform` is written by enough movement/animation/physics systems that `With<Guid>` alone doesn't shrink the ambiguity count |
| `UNIT_CASTEVENT` | done | `crates/benilla-app/src/superwow_events.rs`: a `CastEventFeed` queue the cast handlers push into, drained once per tick by one VM-holding system that fires the event — the pattern `ui_mirror.rs` already uses, and the only way across, since `spell/net.rs`'s `Lifecycle`/`Scene` bundles deliberately hold no `UiScript` (`game_plugins.rs`'s `every_vm_holder_in_update_declares_its_side_of_the_tick` gates that). Edges wired: `START` from `SMSG_SPELL_START` with its wire cast time as `arg5` (an instant raises none — its only edge is `CAST`, which is what the wiki's own START/CAST split means), `CAST` from `SMSG_SPELL_GO`, `FAIL` from `SMSG_SPELL_FAILED_OTHER`, `CHANNEL` from `MSG_CHANNEL_START` with its duration. GUIDs go out in the same 16-hex-digit spelling every other `compat/` surface uses, so `arg1`/`arg2` compare directly against a `UnitExists`/`UnitGUID` return. Not wired: `MAINHAND`/`OFFHAND` — benilla's melee-swing path raises no cast edge at all, so there is nothing to forward. `MSG_CHANNEL_START` names no caster (1.12 sends it for the local player's own channel only), so `CHANNEL`'s `arg1` is self and its `arg2` is 0 |
| `RAW_COMBATLOG` | **done** | `ui_chat/frames.rs`'s `route` — the one funnel every combat line already passes on its way to a window and to `WoWCombatLog.txt`. Two arguments, as its one consumer in grom's corpus destructures them: the printed sentence, and the same sentence with each unit name spelled as its GUID (`PendingCombat::guid_fills`, composed a second time through the same `compose_line`, so the two can only ever differ in the name slots). Fired **before** the `CHAT_MSG_*`, which is what "raw" means upstream — it hooks the combat-log parse, ahead of the client's own formatting. Gated on `has_listener` — the gate nampower's combat-log family already uses — **or on SuperWoW's raw log being open**, since that file is the same `arg2` form written to disk; the composition is skipped under the same one test (`frames::wants_raw_form`), because a raid's log is tens of lines a second. A variant whose template says "you" keeps saying it, because that word is in the *template* and not in a fill — and its consumer depends on exactly that, reading the word and then asking `UnitExists("player")` for its own guid. **Why this row came first:** of SuperWoW's whole surface, it and `CombatLogAdd` are the only two names grom's addons call that this client lacked (`scripts/dll-surface.py --wanted`), and `SuperCleveRoidMacros/Utility.lua:10206` funnels **five** subsystems through this single event — immunity and resist learning, hidden-CC ("afflicted by") detection, debuff-duration learning off the GUID half, and the reactive-proc window that lights **Overpower** and **Revenge**. Its own comment there is why the last of those can come from nowhere else: "SPELL_GO only provides hit/miss COUNTS, not miss TYPES, so it cannot distinguish dodge (Overpower proc) from parry/block/resist". This does **not** by itself fix the Overpower complaint: that needs the dodged-*ability* sentence to be emitted at all, which is its own open item (`benilla-overpower-aura-spelldodged`) |
| `CombatLogAdd("text" [, addToRawLog])` | **done** | `compat/superwow.rs` queues the line; `ui_chat/logging.rs`'s `sync_chat_logging` appends it to `WoWCombatLog.txt` through the same `record` every routed line uses, so it is stamped identically and one writer owns the file. **The second argument names a FILE**, not the event: `Logs\WoWRawCombatLog.txt` is its own literal in the DLL's string pool, a few strings on from `Logs\WoWCombatLog.txt`, and it is the GUID-form log — the same lines `RAW_COMBATLOG` carries as `arg2`. That corrects a first reading of the name ("also fire the event"), which was an inference from the name alone. Dropped while a log is closed, which is upstream's behaviour too. A non-string argument is ignored rather than raising: its one real caller is a debug-trace helper (`BigWigs/Plugins/MageTools.lua:761`) and a raise there would take the addon down for something the player cannot act on. **It is also a detection name**: `SpellRequests.lua:6` is `if CombatLogAdd then hasSuperWow = true`, which gates that whole module |
| `CREATE_CHATBUBBLE` | **done** | the last of SuperWoW's three events, and it needed the bubbles to become **widgets** first: its payload can only be the bubble, and this client drew them straight into the overlay quad lane. `benilla-ui`'s `script/chat_bubble.rs` is now a pool of real frames — anonymous `WorldFrame` children with a backdrop, a tail texture and a `FontString`, which is what the reference's own `CGChatBubbleFrame` is — driven by the app's existing feed, the same split `vplates.rs` already makes for the plates. `arg1` is the frame, which is the only sensible payload and a reading rather than a measurement (the DLL publishes no usage string for an event). Fired **per appearance**, not per pool slot ever built, which is the opposite of `NAME_PLATE_CREATED`'s rule and deliberate: what an addon wants from this is "here is a bubble to skin or move, now", and a recycled frame has been re-anchored, re-sized and re-texted since it was last seen |
| `NameplateRange` | done | one CVar, two readers: `nameplates.rs`'s `NameConfig::range_sq` (the overhead name — introduces a cull where the reference has none at all) and `vplates.rs`'s `VPlateMode::range_sq` (replaces the reference's own hardcoded 20 yd V-key-plate range). Default `80`, the top of the mod's documented 10-80 range — no shipped default is published, so this is the least-restrictive honest choice, not a confirmed number |
| `ChatBubbleRange` | done | `chat_bubble.rs`'s `BubbleConfig::range_sq`, replacing the reference's hardcoded 20 yd. Default `20` (today's exact value) — no shipped default published for this one either, within the mod's documented 10-200 yd range |
| `NameplateMotion` | **done, two of its four values** | the investigation this row asked for had an answer already in the tree: benilla *does* spread plates, with the reference's own SmartScreenRect solver (`crate::smart_rect`, bucket 0). So `0` ("Overlap") is that solver bypassed — the plate sits on its own projected point and nothing is claimed either, since a claim with no solve is half a spread — and `1` ("Default spread") is it, which is today's behaviour and the registered default. `2` ("Smart spread") and `3` ("Compact spread") are the mod's own alternative algorithms, unknowable from here, and **fall back to 1**: a documented silent-equal rather than a refused row, because the benign direction is plates that still do not overlap, and refusing would leave a player no way to turn the spread off at all. The four meanings come from SuperAPI's own panel (`SuperAPIOptions.lua:20-25`), the DLL publishing only the name. `NameplateVerticalSpacing`, which this row used to carry, is **not in the DLL's string pool at all** — another ghost |
| `FoV` | **done, and the hold-back is resolved** | the row was held because the mod's documented default `1.57` looked irreconcilable with `benilla-world`'s `CAM_FOVY` of 0.785 — double, with no obvious reason. **It is the same number.** `1.57` is π/2, which is the reference's own `[camera+0x40]` default of 90° in radians, and that field is not a vertical field of view at all: `player/scoped_view.rs` already divides by it as a *denominator*, because what the reference's camera field expresses is a ratio (its own comment: the spyglass is "a 6× zoom off whatever our normal FOV is, not a literal 15 degrees"). So `FoV` is that ratio, upstream's own default is this client's existing lens **by construction**, and shipping it changes nothing — which is the test's assertion. Clamped to SuperAPI's own slider bounds (0.1–3.14 radians, `SuperAPIOptions.lua:103-105`), and it composes with the spyglass by multiplication. One deviation, in our favour: upstream's panel says "Requires UI Reload"; this one is live |
| `LootSparkle` | done, CVar `LootSparkle`, default `1` | `creature_anim/spell_visual.rs`'s `arm_loot_fx` grew a **GameObject** arm beside its unit and corpse ones, hanging the same `"HARDCODED Loot Art"` row (`0x13`) at the same tag. 1.12 sparkles a lootable corpse and nothing else — a chest, a herb, a vein or a quest object is found by eye — and sparkling those arrived in **2.3.0** ("interactable game objects sparkle and display their names"), which is what the mod backports: upstream describes it as "the sparkling effect on lootable treasure". The test takes **two** arms, because "lootable treasure" is neither one alone: the server's own per-viewer `GO_DYNFLAG_LO_ACTIVATE` in `GAMEOBJECT_DYN_FLAGS` (`GameObject::ActivateToQuest`), documented on its field reader as "the sparkle" — but vmangos raises it through `ActivateToQuest`, so on a chest it means *quest* loot and keying on it alone would light up nothing else — **or** `GAMEOBJECT_TYPE_CHEST`, which is exactly chests, herbs and mining nodes, treasure by construction and a type the client reads without the server's help, excluding `GO_FLAG_IN_USE`/`NO_INTERACT` so an emptied or disabled chest stops. Both arms are a judgement about what the mod does, not a trace of it: if only quest objects light up the first is doing all the work, if doors and signs do the second is too wide. Defaulted **on**: upstream publishes no default, and the sparkle is present on this install with SuperWoW loaded, which is what "as if its default config loaded" means here; `SetCVar("LootSparkle", "0")` is stock 1.12. `FxStage` is immaterial for this effect and the row no longer claims otherwise — `Particles\LootFX.m2` (the `"HARDCODED Loot Art"` row's own model, extracted from this install) holds **one** 2400 ms sequence with `flags = 0`, and bit 0 clear is a looping sequence, so `FxAnimLife::arm` repeats it whatever the stage says |
| Healing text, uncap sounds, selection-circle style, interface volume | **registered, stored only** | all four are in SuperAPI's own options panel, which reads and writes them (`SuperAPIOptions.lua`), so registering is what makes that panel round-trip and stops the engine's `unknown CVar` warning — it is not a claim that the behaviour arrived, the bargain `ShowVKeyCastbar`'s row states at length. `SelectionCircleStyle` ships `1`, the art this client draws; its own labels say 2 and 3 need a texture the player downloads and we do not ship, and 4 needs the ring rotated to the unit's facing. `UncapSounds` ships `1` because **it is already this client's behaviour**: the reference caps simultaneous sounds and benilla never did. `HealingText` ships `0`, the reference's behaviour — 1.12 floats no heals at all (`combat_text`'s own header says so) — and the path to wiring it is short and written down in `cvars.rs`: `SMSG_SPELLHEALLOG` is already parsed for the chat line and `combat_text` already takes a spawn message, so what is missing is only the *look*, which is authored content rather than a binding. `InterfaceVolume` is the one row **no addon here writes at all**, and benilla mixes UI sounds on the master bus with no second fader. **Outline/shadow text, force-show-auras and XP text are ghosts**: none of those names is in the DLL's string pool, and nor is `NameplateVerticalSpacing` — they came from the early wiki reading, not from the binary |
| Macro limit 255→510 | done | `script/macros.rs`'s `MAX_MACRO_BODY`; `ui_script/manifest.rs`'s `install_macro_letters_patch` re-patches the stock FrameXML's `SetMaxLetters`/char-count string at boot, since both come from the player's own install |
| Targeting-circle spells (Blizzard, Flamestrike) no longer refuse movement | done | `cast_target::is_ground_targeted` (`spell/cast_target.rs`) exempts them in `validator::cast_moving_refusal` (`spell/validator.rs`); the real cast-time interrupt-on-move rule (`inflight.rs`) is untouched |
| Ranged abilities (Aimed Shot) firing `SPELLCAST_START` | done | already satisfied — `spell/net.rs`'s `spell_start` already opens the bar on any real `SpellCastTimes.dbc` duration rather than the reference's narrower ranged-spell suppression (see the `has_cast_time` comment there); confirmed by the existing test `a_timed_ranged_cast_opens_the_shot_bar_but_an_instant_shot_does_not` |
| Friendly-player item-visibility range limit removed | todo | not investigated this session — need to find where benilla currently gates item-row/tooltip visibility by range for a friendly player, if it does at all |
| `ShowVKeyCastbar` | **registered, stored only** | pfUI writes `0` at `modules/nameplates.lua:3` ("disable original castbars") under `pcall`, and that write was one of the session log's six `unknown CVar '…' (not host-registered) — ignored` warnings. **Provenance, measured not assumed**: the name appears *nowhere* in this OctoWoW install except that one pfUI line — `grep -rli ShowVKeyCastbar` over the whole tree hits one file, and neither `WoW.exe` nor any of its eighteen DLLs (SuperWoW's included) carries it. So no mod here registers it and **there is no published default to match**; pfUI writes it defensively for whichever client does. Registered in `cvars.rs` as `ours("ShowVKeyCastbar", "0", …)` and **stored, not wired**: benilla's V-key plates have no cast bar to suppress (`benilla-ui`'s `script/nameplate.rs` header says so outright, and `vplates.rs` draws name, level, health bar and raid mark and nothing else), so `0` *is* this client's behaviour rather than a chosen value, shipping `1` would advertise a bar that does not exist, and an observer would give a knob two positions with one picture. If a plate cast bar is ever built this row becomes its switch |

### SuperWoW's own manifest, read off the DLL — the remaining work is now a closed list

`scripts/dll-surface.py` finds the names a DLL points at; `SuperWoWhook.dll` goes further and
**publishes its own usage strings**, in one contiguous block beside the names. So the arity and the
argument *meaning* of every remaining function are measured here, not inferred from the wiki — the
same trick that read `VanillaHelpers`' two blips. Three corrections came straight out of it:

- **`SUPERWOW_COMBAT_LOG_EVENT` does not exist.** The DLL registers exactly three events:
  `UNIT_CASTEVENT`, `RAW_COMBATLOG`, `CREATE_CHATBUBBLE`. That name appears nowhere in the pool, so
  the row above that called its parameter schema "its own sub-project" was a sub-project for a
  ghost. Deleted rather than carried.
- **`IsIndoors` is capital-I**, beside `IsSwimming` and `IsMounted` — not the lowercase `isIndoors`
  this file and `self_movement.rs` both guessed at. All three are already live off one feed
  (`SelfMovement`, built for ClassicAPI's `State` namespace), so that whole clause of the "needs a
  self-movement snapshot" row was answered before it was written. `GetSpeed` rides the same snapshot: the
  speed block's run and swim rates.
- **The detection pair is `SUPERWOW_STRING="SuperWoW 2.2 by Balake"` and `SUPERWOW_VERSION="2.2"`**,
  both quoted, assigned by a `superwowInfo.lua` the DLL carries. Ours had the string without its
  author clause and the version as a *number*. Fixed, and welded by a test.

The usage strings, verbatim, for what is left:

| Usage string, as the DLL prints it | Status |
|---|---|
| `CombatLogAdd("text" [, addToRawLog])` | **done** — the second argument is why this row is here: nothing in the corpus passes it, and it would have been missed |
| `TrackUnit("unit")` / `UntrackUnit("unit")` | **done** — a set of **guids** in the VM (`compat/superwow.rs`), read by the minimap's blip pass as a **fourth always-show clause** beside the reference's own three (`shows_tracking_dot` in `minimap/blips/dots.rs`; `tracked_creature` stays exactly `0x5ed210`). So a tracked unit gets the ordinary tracked-unit cell, hover name and distance cull, and nothing new is drawn. Guids rather than tokens, so a tracked raid member keeps its dot while the roster shuffles its token. **Why it is a real feature and not a cosmetic one:** 1.12 draws party members on the minimap and raid members **nowhere** — `emit_party_dots` walks `party_slots()`, which is what the reference's own placement does — and pfUI puts the whole raid on it with these two, for every party and raid token on `PARTY_MEMBERS_CHANGED`/`RAID_ROSTER_UPDATE`/`PLAYER_ENTERING_WORLD` under `C.unitframes.track_group`, each inside a `pcall`. So on a client without the function the feature is simply absent, which is what it has been here. The set is read off the VM handle the blip system already holds rather than behind a resource of its own, because `BlipInputs` is at the 16-param ceiling |
| `UnitPosition("unit")` | done |
| `GetPlayerBuffID(buffIndex)` | done |
| `UnitNameplate("unit")` | **done** — `compat/superwow.rs`, over `NamePlates::frame_for_guid`, through the **same** `plate_frame` wrapper ClassicAPI's `C_NamePlate.GetNamePlateForUnit` uses, so the two names cannot hand back different objects for one plate. Welded by a test that asserts exactly that, because an addon may feature-detect either |
| `CanlootUnit("unit")` | **done** — needed no new feed: `UnitState` already carries `dead` and raw `dynamic_flags`, so it is the loot sparkle's own two-part test (`shows_loot_sparkle`: `unit_is_dead() && unit_lootable()`) read through the token map instead of the ECS, and a corpse that sparkles answers 1. Bit `0x1` is **per viewer** on the server — vmangos raises it only for players who may loot — so "can" really means can. **Note the lowercase `l`**: the *usage* string says `CanlootUnit` where the registered name is `CanLootUnit`; the registered name is what an addon calls, and the typo is in the error message only |
| `GetMapPositionWorldLoc(continentIndex, zoneIndex, mapX, mapY)` | **done** — the **inverse of `GetPlayerMapPosition`**, which is the assertion the test makes rather than checking three numbers: `benilla-world`'s `map_proj::zone_world` is the reference's `0x4a7100`, whose own note is that used one axis per call it inverts the `zone_uv` that verb answers from. The law is transcribed into `benilla-ui` (which does not depend on `benilla-world`) and the round trip is welded. `mapX` is the horizontal fraction and so the world **Y** axis, `mapY` the vertical and so world **X** — `WorldMapArea`'s own convention, and why the returns are a world *loc* |
| `GetMapBoundaries(continentIndex, zoneIndex)` | **done** — both indices are the pair `SetMapZoom` takes, 1-based with zone `0` the whole continent, resolved through one new `worldmap::loc_rect_at` that the hover grid's own windowing now shares, so no two readers of a selection can disagree about which rect it means. **Returns in `WorldMapArea.dbc`'s own field order** (LocLeft, LocRight, LocTop, LocBottom): upstream publishes the argument list and not the returns, and nothing in the corpus calls it, so the row's layout is the only order with evidence behind it |
| `GetSpeed()` (no usage string: it takes no argument) | **done** — `runSpeed, swimSpeed`, the wiki's pair: the player's speed block's `run` and `swim` rates in yards a second (7 is an unbuffed run), two fields on the posture snapshot filled by `ui_unit.rs`'s `feed_self_movement`. They are rates, so they hold their value standing still; the speed moved at this tick is ClassicAPI's `GetUnitSpeed("player")` |
| `GetInboxItemLink(messageIndex)` | done (built for ClassicAPI's `Mail`) |
| `GetTradeSkillItemLink(index[, spellLink])` | **done** — truthy, the second argument answers the **recipe's** spell link instead of the product's item link, which is the only way to link a recipe that makes no item: an **enchant**, whose `product_item` is 0 and which therefore answers nothing at all on the stock surface. pfUI knows that corner from the other side, hooking `GetCraftItemLink` to turn `spell:` links back into `enchant:` ones for players on an *old* SuperWoW (`modules/superwow.lua:48-73`, skipped once `SUPERWOW_VERSION` is set) |
| `LootSlot(slot [, force])` | done — the usage string confirms the shape this file already carried |
| `CastSpellByName(name [, "unit"])` | **done, both forms** — see its own row in the table above; the usage string is what named the second argument a unit **id** rather than a name |
| `GetSoundDriverName(driverIndex)` | **deliberately not built** — with `GetSoundDevices`, `GetNumSoundDrivers`, `GetLoadedSoundDriver`: four getters over an audio-driver enumeration. Each one's *return shape* is unknowable from here (is a loaded driver an index or a name? is a device list a table or multiple returns?), nothing in grom's corpus calls any of them, and benilla has one backend and no enumeration to report. So all four would be guessed shapes over invented data, which is the same bargain `KEY_DOWN`/`KEY_UP` lost in the nampower section: a guessed shape an addon switches on is worse than an absent name it can feature-detect |
| `GetQuestIDForLogIndex(questIndex)` / `GetQuestLinkForLogIndex(questIndex)` | done |
| `GetQuestLinkForID(questID)` | **done for a quest in the log**, nil otherwise — which is also what upstream answers on the first call for one it has to fetch (`Requesting quest ID %d from server` is the DLL's own next string). The gap is one feed, not new protocol: `ui_quest_log.rs` already runs an ask-once `CMSG_QUEST_QUERY` template cache, so finishing it means a request queue out of the VM and an (id → title, level) feed back. **This row also corrected the link format for both getters**: the DLL's own formatter is `\|cffffff00\|Hquest:%d:%d\|h[%s]\|h\|r`, and ours had been built without the colour wrapper on the reasoning that it matched the stock shift-click — but 1.12 has no quest links at all, so there was no stock shape to match and the measured one is the only authority |
| `ImportFile("filename")` / `ExportFile("filename","text")` | done, under nampower's fence. **Upstream's own folder is `Imports\<name>.txt`** (two more of its literals), where ours is `benilla-config/CustomFiles/` — the deviation is written up in the file-and-credential section below. **The raw combat log is a third file literal in the same pool** (`Logs\WoWRawCombatLog.txt`), which is what `CombatLogAdd`'s second argument names and which `ui_chat/logging.rs` now keeps beside the ordinary one |

**The four chat-bubble rows are now live.** `ChatBubblesWhisper`, `ChatBubblesRaid` and
`ChatBubblesBattleground` are nampower's `NP_ChatBubbles*` under SuperWoW's own names, writing the
same `BubbleConfig` fields — two mods, one knob, last writer wins, as the nameplate reach already
is — and each keeps `0`, because the reference bubbles none of those three kinds.
`ChatBubblesCreatures` is SuperWoW's alone and the only *behaviour* of the four: it splits the
monster say and yell kinds out of `ChatBubbles`, which 1.12 gates them under. It ships `1`, so an
untouched client bubbles them exactly as 1.12 does, and it **narrows** `ChatBubbles` rather than
standing beside it — the mod hooks the reference's own gate (`0x608b0d`), and a switch added at
that site can only subtract; the other reading would bubble creatures with the master switch off,
which is a surprise no setting advertises. All four are welded to their struct literals in
`cvars.rs`'s own defaults-mirror test, the `benilla-cvar-default-trap` discipline.

**`CREATE_CHATBUBBLE` is done, and so is `C_ChatBubbles.GetAllChatBubbles`** — one piece of work
closed both, plus pfUI's bubble skin. The wall was that a bubble's payload can only be the bubble
and this client's bubbles were not Lua frames: they were drawn straight into the overlay quad lane,
faithful on screen and unreachable from Lua. They are a **widget pool** now
(`benilla-ui`'s `script/chat_bubble.rs`): anonymous `WorldFrame` children with a backdrop
(`0x4b0a35` is `SetBackdrop`), a tail texture and a `FontString` — which is what the reference's own
`CGChatBubbleFrame` is, and how addons of the era found bubbles before SuperWoW published the event.

The app keeps everything a bubble's *existence* depends on — the spawn gate, the lifetime, the fade,
the range re-test, the stacking sort and the text measurement that sizes the frame — and hands the
result over per live bubble, the same split `vplates.rs` makes for the plates. Three things improved
by the move rather than being preserved by it:

- The bubbles now sit at frame **levels 2, 3, 4…** over the V-plates at level 1, which is the
  reference's own order (`0x4b12d5`-`0x4b1312`); the quad band had them *underneath*, a deviation
  `ui_pass::overlay_z` carried in a comment. That band is gone, and the lane is down to one tenant.
- The art is loaded, tiled and bleed-inset by the UI pass like any other frame's, so
  `chat_bubble.rs` no longer carries its own texture resource or its own half-texel inset.
- The system moved **before** the paint. It had been inside `UiQuadAppend`, the window *after* the
  extract — right for an appender, a frame late for a feed.

**What a test had to prove, and does**: pfUI's own `ScanBubbles` loop, transcribed, finds the
`FontString` with the line and its chat-type colour, blanks the one Texture region and parents its
own frame to the bubble; and a bubble handed over as state comes out of the *extract* as drawn quads
— both backdrop halves, the tail, and the text at the em the app measured the box with. A test that
only checked the widgets would have passed with nothing on screen.

And the CVars it registers, as names: `NameplateRange`, `NameplateMotion`, `ChatBubbleRange`,
`ChatBubblesRaid`, `ChatBubblesBattleground`, `ChatBubblesWhisper`, `ChatBubblesCreatures`,
`BackgroundSound`, `UncapSounds`, `InterfaceVolume`, `LootSparkle`, `HealingText`,
`SelectionCircleStyle`. Three of the bubble four are already live under nampower's `NP_*` spellings
on the same fields (`chat_bubble.rs`'s `BubbleConfig`), so those are aliases to add rather than
behaviour to build — the same "two mods, one knob" the nameplate reach already is. `HealingText`
carries its own description in the pool: *"Toggle display of in-world healing feedback"*.

## nampower — **two different mods share this name; this bundle ships the second**

A correction worth stating plainly, because it was wrong here for most of this project's life. The
original research targeted **`namreeb/nampower`**, whose entire effect is one cast-timing rule and
which exposes *no Lua API at all*. That is a real mod and the rule is correctly ported — but it is
not what the OctoWoW bundle runs.

This install ships **pepo's nampower v2**, a much richer fork with a real Lua-facing surface: a
block of `NP_*` CVars and `GetNampowerVersion()`, driven by the bundled `NampowerSettings` addon.
Live addon testing is what surfaced this (the addon asked for `GetNampowerVersion`, which
namreeb's mod has no concept of). Upstream has since moved again: `pepopo978/nampower` now 404s,
and **`brues-code/nampower`** — same author as the ClassicAPI this bundle uses — is its live
continuation and the source of every CVar default below.

One consequence worth flagging: the nameplate-distance feature was attributed to SuperWoW earlier
in this file on the strength of the namreeb research. pepo's v2 has its own
`NP_NameplateDistance`, so **both** mods offer that knob, and both now drive the same reach here.

| Area | Status | Notes |
|---|---|---|
| Cast-ready timing rule (namreeb's, and pepo's simplest case) | done | no Lua surface; `PendingCast::arm` in `crates/benilla-app/src/spell/inflight.rs` opens the guard from the spell's own known cast time at send, not a round trip through `SMSG_SPELL_START`; `SMSG_SPELL_DELAYED` pushback still extends it. This is the always-on version of what pepo's v2 makes configurable — see the stored-only row below for why that configurability is not wired |
| `GetNampowerVersion()` | done | `script/compat/nampower.rs`, reporting `2.8.6`. The number is a claim about *surface*, not about benilla's code (same reasoning as `CLASSIC_API_VERSION`). `NampowerSettings` has exactly one version gate, `HasMinimumVersion(2, 8, 6)`, guarding exactly one setting: `NP_NameplateDistance` — which is also the one nampower CVar wired to real behaviour here. So 2.8.6 is the lowest version that still shows the only knob that genuinely works, and no higher: claiming more would assert the queue/buffer machinery of later releases (upstream documents through 4.5.0) that this client does not implement. The addon prints its own "update available" notice below its latest, which is accurate |
| `NP_NameplateDistance` | **done, live** | the only `NP_*` row with a real engine reader. Drives both nameplate consumers — `nameplates.rs`'s `NameConfig::range_sq` (overhead names) and `vplates.rs`'s `VPlateMode::range_sq` (V-key plates) — i.e. the same knob SuperWoW's `NameplateRange` drives. **Two mods, one knob: last writer wins**, which is what a player moving either slider expects; neither is silently ignored. Each is clamped to the range its own mod documents: nampower 5..200 (the addon's own slider bounds in `settings.lua`), SuperWoW 10..80. Default `80` — upstream publishes *no* fixed default for this one ("Defaults to whatever was set by the game or vanilla tweaks"), so it keeps benilla's existing reach rather than inventing a number |
| The other 22 `NP_*` CVars | **superseded: 20 stored only, 2 live** | registered in `cvars.rs` with the mod's own documented defaults so the settings panel reads, writes and persists correctly — and consumed by nothing. benilla implements no spell-queueing system for them to tune: we carry namreeb's simpler always-on cast rule, not pepo's queue windows, dynamic latency buffer, retry and quickcast machinery. Storing them keeps the addon's UI truthful about what the player chose; claiming they change casting would be a lie the player would feel at the keyboard. They are listed in `cvars.rs`'s `LUA_ONLY` test table (whose rule is "a registered row needs a reader, or a named reason its reader is Lua") with that reason. The rows: the six `NP_Queue*` toggles, the four `*QueueWindowMs`, the four buffer knobs (`NP_MinBufferTimeMs`, `NP_MaxBufferIncreaseMs`, `NP_NonGcdBufferTimeMs`, `NP_OnSwingBufferCooldownMs`), `NP_ChannelLatencyReductionPercentage`, and the seven behaviour toggles (`NP_DoubleCastToEndChannelEarly`, `NP_InterruptChannelsOutsideQueueWindow`, `NP_OptimizeBufferUsingPacketTimings`, `NP_PreventRightClickTargetChange`, `NP_QuickcastTargetingSpells`, `NP_ReplaceMatchingNonGcdCategory`, `NP_RetryServerRejectedSpells`). **Superseded:** `NP_SpellQueueWindowMs` and `NP_QueueSpellsOnCooldown` are now LIVE — they are the explicit queue's own two knobs; see "The queue, and the one verb that needs it" |
| pepo v2's wider surface beyond this addon | todo | upstream's README documents much more than `NampowerSettings` drives — later releases add `NP_SpamProtectionEnabled`, `NP_PreventMountingWhenBuffCapped`, the greater-demon autocast pair, `NP_PreventRightClickPvPAttack`, `NP_QuickcastOnDoubleCast`, and a family of events (`SPELL_START_SELF`/`_OTHER`, `AUTO_ATTACK_SELF`/`_OTHER`, `SPELL_HEAL_BY_SELF`, `AURA_CAST_ON_SELF`…). None is registered, because nothing installed asks for them; add them when an addon does, and raise `GetNampowerVersion` to match only then |
| `GetNampowerVersion()` now reports **4.0.0** — and what the gate that opens actually reaches | **supersedes the `2.8.6` row above, which is now stale as a statement of the code** | `script/compat/nampower.rs`'s `NAMPOWER_VERSION` is `(4, 0, 0)`, set at the maintainer's explicit request; that file carries the full trade. The consequence this row exists to record: the number is not only read by `NampowerSettings`. **pfUI's `libs/libdebuff.lua:38-99` gates its entire debuff pipeline on `>= 3.0.0`** — below it the library prints "Debuff tracking disabled! Please update Nampower to v3.0.0 or higher" and raises `StaticPopup_Show("LIBDEBUFF_NAMPOWER_UPDATE")`, i.e. fails **loudly**. At `4.0.0` the gate passes, so the library enables five `NP_Enable*` CVars and registers `AURA_CAST_ON_SELF`/`_OTHER` and `DEBUFF_ADDED_OTHER`/`DEBUFF_REMOVED_OTHER` — which, before the rows below, were CVars that did not exist and events nothing fired. The version claim converted a loud failure into a silent one. The rows below are the other half of that claim being made good; `GetPlayerGuid`/`IsPlayerGuid` in the ClassicAPI section are the third half |
| The five `NP_Enable*` event switches | **superseded: three live, two stored only** | `cvars.rs`, all five at upstream's own documented `default 0` (`brues-code/nampower`'s `EVENTS.md` states it per row); names taken off the shipped `nampower.dll` (`strings` lists each beside its own "Set <name> to " line). pfUI's `libs/libdebuff.lua:56-88` writes all five at `PLAYER_LOGIN`. **`NP_EnableAuraCastEvents` is LIVE**: a `CvarChanged` observer moves `ui_cast_events.rs`'s `AuraCastFeed::enabled`, and off, the packet path queues nothing at all. `NP_EnableSpellStartEvents`, `NP_EnableSpellGoEvents`, `NP_EnableAutoAttackEvents` and `NP_EnableSpellHealEvents` are **stored only**, in `cvars.rs`'s `LUA_ONLY` table with that reason: benilla emits none of those event classes (see the `todo` row below for what each would need). Registering them is what stops the engine warning; it is *not* a claim that the stream arrived, and the chat line libdebuff prints ("Enabled 5 Nampower CVars") therefore over-reports by four. `NP_EnableSpellEnergizeEvents` and the `NP_EnableUnitEvents*` family exist upstream and are not registered — nothing installed writes them . **Superseded by the rows below and by "The event table, accounted for":** `NP_EnableAuraCastEvents`, `NP_EnableSpellStartEvents` and `NP_EnableSpellGoEvents` are now LIVE, read by `NpCastGates` in `ui_cast_events.rs`; the two unit-event switches stay stored only because nothing produces those events yet |
| `AURA_CAST_ON_SELF` / `AURA_CAST_ON_OTHER` | done, gated on `NP_EnableAuraCastEvents` | `crates/benilla-app/src/ui_cast_events.rs`'s `AuraCastFeed`: a second queue beside the `UNIT_CASTEVENT` one, pushed by `spell/net.rs`'s `on_spell_go` (where `Spell.dbc` is already in hand) and drained by the same VM-holding `drain_cast_edges`, behind the two cast families. Folded out of `SMSG_SPELL_GO`'s caster and **hit list** plus the spell's aura-applying effects: **one event per hit target per effect whose `EffectApplyAuraName` is nonzero**, which is upstream's own rule and the reason libdebuff dedupes inside 100 ms. The nine arguments are upstream's (`int spellId, string casterGuid, string targetGuid, int effect, int effectAuraName, int effectAmplitude, int effectMiscValue, int durationMs, int auraCapStatus`, matching the `%d%s%s%d%d%d%d%d%d` signal format in `nampower.dll`), and the shape was taken from the two live consumers' own destructures — `libs/libdebuff.lua:1105-1113` and `modules/innervatecall.lua:58-67`. **The SELF/OTHER split is by target, not caster.** GUIDs use benilla's own bare 16-hex spelling, as every other `compat/` GUID does. A ground-targeted AoE's GO carries no hit list and raises nothing: inventing the caster as the target would report Blizzard's area aura as landing on the player. `arg9` is computed from the target's `UNIT_FIELD_AURA` occupancy (bit 0 buff half full, bit 1 debuff half) |
| `DEBUFF_ADDED_OTHER` / `DEBUFF_REMOVED_OTHER` | done, ungated (upstream gates neither) | `crates/benilla-app/src/ui_aura.rs`, inside the existing VM-holding `feed_auras` and after it has pushed the aura lists, so a handler that asks `C_UnitAuras` about the unit it was just told about cannot get a contradicting answer. A **delta on the `UNIT_FIELD_AURA` spell-id dwords**, driven off `net::FieldChanged` edges inside that 48-dword span — the same trigger `creature_anim::spell_visual`'s `arm_aura_state_fx` already uses — so a frame with no aura change does no work at all. First sight of a unit **seeds** the memory and fires nothing: an aura that was already on a mob we had never seen was not newly added, the descriptor keeps no caster for it, and a crowd would otherwise cost a burst of Lua dispatch on streaming in. Seven arguments, upstream's and identical across all eight buff/debuff events: `string guid, int luaSlot, int spellId, int stackCount, int auraLevel, int auraSlot, int state` — every column a field of the descriptor benilla already parses, `auraSlot` **0-based** as upstream reports it (pfUI adds 1 at `libdebuff.lua:1350`), `luaSlot` the `UnitDebuff` index through the same hidden-aura filter the aura lists use and `0` for a hidden aura, `state` 0 added / 1 removed. **Removals fire before adds** within one delta, because pfUI keys slot ownership on the raw slot and clears that key on removal (`libdebuff.lua:1507-1512`) — the other order would wipe the entry the add just wrote |
| `durationMs` (`arg8`) for a combo-point or level-scaled `SpellDuration.dbc` row | todo | `ui_cast_events.rs`'s `aura_duration_ms` answers the row's `Duration[0]` when `Duration[1]` is 0, and **`0` otherwise** — including the permanent sentinel and a missing row. `0` is the consumer's own documented "absent" path. Reporting `Duration[0]` for a scaling row would quote 8 s for an 18 s five-point Rupture, and a debuff bar counting down to the wrong moment is worse than one that does not count down. What it would take: settling *which* input the row scales on (caster level vs combo points) per row, and reading the combo points as they stood at the cast rather than after the finisher consumed them. Upstream also promises "includes client modifiers if you are the caster": `spell/mods.rs` stores the server's `SPELLMOD_*` cells but has no duration reader, so this is the unmodified DBC length |
| A stack-count change as a buff/debuff edge (`state` 2) | todo, deliberately | Upstream's legend has `2 = modified (stack change)` and its prose says the events fire "whenever a buff/buff **stack** … is added or removed", which reads as: a stack increase is an ADDED and a decrease a REMOVED, both with `state` 2. Not emitted here. Nothing in the corpus reads `arg7` at all; the watch span is the spell-id dwords alone, so a stack move inside a slot that keeps its spell is not an edge this sees; and under that reading a stack *decrease* would make pfUI clear a live debuff's slot ownership and its timer (`libdebuff.lua:1521-1540`), which is the wrong-timer failure this whole family exists to avoid. Costs nothing for the timers: a refresh's duration comes from `AURA_CAST`, which fires on every `SMSG_SPELL_GO`, and pfUI knows DEBUFF_ADDED does not fire on a refresh (`libdebuff.lua:1427`) |
| `DEBUFF_ADDED_SELF` / `DEBUFF_REMOVED_SELF`, `BUFF_ADDED_*` / `BUFF_REMOVED_*` | **superseded: six of eight built** | The other six of upstream's eight buff/debuff events, same seven arguments. The `*_SELF` pair is the player's own half of the delta `ui_aura.rs` already computes, and the `BUFF_*` pair the positive half of the slot range it already walks past, so all six are small additions to the same loop. Not built because nothing installed registers one: pfUI's libdebuff takes only the two `*_OTHER` names . **Superseded:** all six `*_SELF` names and the two `DEBUFF_*_OTHER` names fire from `ui_aura.rs`; only `BUFF_ADDED_OTHER`/`BUFF_REMOVED_OTHER` are left, and those stay out deliberately — see "The event table, accounted for" |
| `SPELL_START_SELF`/`_OTHER`, `SPELL_GO_SELF`/`_OTHER`, `AUTO_ATTACK_*`, `SPELL_HEAL_*`, `SPELL_CAST_EVENT`, `SPELL_FAILED_OTHER` | **superseded: fired** | `libs/libdebuff.lua:863-869` registers all six families, and its `libdebuff_*_hooks` broadcast surface is what feeds `libs/libpredict.lua` (HoT send tracking), `modules/swingtimer.lua` and `modules/actionbar.lua`'s prowl hook. The start/go pair's packets are already folded into `ui_cast_events.rs`'s `CastEdge::Start`/`Cast`, so most of the data is in hand — but upstream's shapes want `itemId`, `castFlags`, `spellType` and `corpseOwnerGuid` columns this client does not carry, and those consumers key on arguments it would have to guess. `AUTO_ATTACK_*` needs a melee swing edge no path here raises at all (`CastEdge`'s own note). `SPELL_HEAL_*` needs `SMSG_SPELLHEALLOG`'s amount, which nothing reads. Guessing a column here is the same silent-failure shape the four rows above were written to avoid . **Superseded:** `SPELL_START_*`, `SPELL_GO_*`, `SPELL_FAILED_*`, `SPELL_DELAYED_SELF`, `SPELL_CHANNEL_START`/`_UPDATE` fire from `ui_cast_events.rs` and `SPELL_CAST_EVENT` from `ui_self_cast.rs`. Still unfired of this row: `AUTO_ATTACK_*` and `SPELL_HEAL_*`, which are combat-log producers, not cast-queue ones — they belong with the block in "The event table, accounted for" |

## UnitXP_SP3 — confirmed (open source, multiple mirrors)

**The two commands built last were a defect, not a gap.** Defining `UnitXP` at all is what makes
`SuperCleveRoidMacros` believe the whole family is present — `CleveRoids.hasUnitXP = pcall(UnitXP,
"nop", "nop")` (`Init.lua:274`), which succeeds here because the dispatcher's fall-through does not
raise — so four macro conditionals ran against commands this client did not implement:
`[insight]`, `[noinsight]`, `[behind]`, `[nobehind]`, each with a count mode as well. The
fall-through answers the stock `UnitXP(unit)` getter's `0`, and every one of those conditionals
compares against `true` **literally** (`== true`, `~= true`), so `[insight]` and `[behind]` could
never fire while `[noinsight]` and `[nobehind]` always did. The addon had no way to notice. That is
why both commands answer a **boolean** rather than 1.12's `1`/nil flag shape, and why a pair they
cannot measure answers **nil** rather than a fabricated `false` — the two directions are read
separately, so "cannot say" has to be distinguishable from "no".


| Area | Status | Notes |
|---|---|---|
| `UnitXP(command, ...)` dispatcher | done | `compat/unitxp.rs`. No documented detection global for this one — defining `UnitXP` at all is what an addon's `if UnitXP then` finds. **Collision note**: stock 1.12 already has its own single-argument `UnitXP(unit)` (experience points, `PLAYER_XP`); the mod shadows it on a real install exactly as a detour falls through to the original, so this dispatcher's unrecognised-command branch now carries that stock getter's exact behaviour (moved out of `script/unit/bindings.rs`, which no longer registers `UnitXP` itself — only `UnitXPMax` stayed there, untouched) |
| `distanceBetween(unit1, unit2)` | done | player side: `inspect.rs`'s `UnitReach::dist_sq` (works whenever one side is `"player"`). Both-non-player side: `UnitState.position` (player/target/targettarget/npc/mouseover only, same reach as SuperWoW's `UnitPosition`) |
| `target("nearestEnemy")` | done | queues `SelectionRequest::NearestEnemy` (`script/unit/mod.rs`) onto the same selection queue `TargetUnit`/`TargetLastEnemy` use, so a UnitXP target and a stock one commit through one path in call order. Handled by `target::scan::target_nearest_enemy`, which reuses `scan::best_enemy` over the **existing** candidate scan the tab-target and attack-order paths already run — so "nearest" means exactly what it does there (off-centre-plus-distance score, fighting-me bonus, on-screen first), not a second notion of nearest. Its own message+system rather than an arm in the drain: pulling the whole `TargetScan` into that shared system broke a UI-only test harness and cost +16 ambiguity pairs, the same reason `AttackNearestRequest` is already split out |
| `target("nextMarkedEnemyInCycle"/"previousMarkedEnemyInCycle")` | done | `SelectionRequest::MarkCycle { forward }`, handled in the selection drain (`target/click.rs`) off `GroupState::raid_targets`, walked slot-7-to-0 so the order is skull-first as the README documents; steps from whichever marked unit is held, wrapping, and enters at the skull (forward) or star (back) end when nothing marked is held. Only marks on a streamed unit are in the cycle |
| `inSight(a, b)` | **done** | the blocker this row used to carry was "needs a real raycast with no current binding-layer access" — and the raycast now exists: the nameplate-occlusion work built `vplates.rs`'s `camera_can_see` over `WorldCollision::ray_body`. `inSight` is the same body-layer ray from the **player's chest** instead of the camera's eye (`camera_can_see` lifts and backs off the target end itself, so both ends sit at body height and neither unit's own floor can be the thing in the way). Computed app-side into the per-token `UnitReach` record `distanceBetween` already reads, because only the app can trace the world. **Player-anchored**: one side must be `"player"`, which is what all eighteen call sites in grom's corpus pass |
| `behind(a, b)` | **done** | this file called it *unconfirmed* — "this session's earlier research pass guessed at `AoE`/`meleeAutoAttack`/`behind`/`timer` variants this README doesn't mention; treat those as unconfirmed until seen elsewhere". It is now **seen elsewhere**: ten call sites in `SuperCleveRoidMacros/Conditionals.lua`, with the argument order documented by its own readers (`[behind]` is "Player is behind target" and passes `("behind", "player", unit)`), so `behind(A, B)` asks whether **A stands in B's rear arc**. The arc is the rear **hemisphere**, which is what this realm's server means by behind — vmangos tests `!HasInArc(M_PI, attacker)`, the same rule that accepts or refuses Backstab — taken flat, so a ledge above a mob's back still counts and directly overhead does not. `in_rear_arc` in `ui_unit.rs`, with its own test |
| `target` distance-cycles, `worldBoss`, `rangeCone`, `notify` | todo | `nextEnemyConsideringDistance`/`nextEnemyInCycle` (the 41-yd distance-banded cycles) would need a third cycle threaded through `TabHistory`, which is keyed to its own two sides; `worldBoss` needs classification data that does not reach here; `rangeCone` tunes the scan's own cone constant, not a Lua-settable knob today; `notify` needs OS-level taskbar-flash/system-sound. **Nothing in grom's corpus calls any of them** — the measured call counts are `distanceBetween` 21, `behind` 10, `inSight` 8, `target` 5 |
| `modernNameplateDistance` | **built** | The command's name says distance; its own checkbox says what it does — **"Proper Nameplates Occlusion"** (`UnitXP_SP3_Addon.xml:151`), with three sibling options in that panel gated on it ("Need Proper Nameplates Occlusion to be also enabled"). So it is line-of-sight culling, not reach: benilla's reach is `NameplateRange`/`NP_NameplateDistance`, which have their own rows. 1.12 draws a plate for any unit in range whether or not a wall stands between, which is why a pull through a wall shows its whole room. Stored as the new `NameplateOcclusion` CVar rather than as private state, so it persists, appears in `/console`, and reaches the engine through the one `CvarChanged` path every other nameplate knob uses. **Two readers, as the reach CVars have**: `vplates.rs`'s `VPlateMode::occlusion` (V-key plates) and `nameplates.rs`'s `NameConfig::occlusion` (overhead names), sharing one `camera_can_see` — they must agree, because a unit with a plate has no overhead name and vice versa, so culling only one would swap a unit's plate for a floating name instead of hiding it. The ray is cast from the **camera**, not the player: the plate is drawn where the camera projects it, and in third person the two origins disagree often. It aims `OCCLUSION_AIM_LIFT` above the unit's origin (a transform sits at the feet, so a ray aimed there skims the ground and hides every unit on a slope) and stops `OCCLUSION_BACKOFF` short (so the floor under the unit's feet cannot count as the thing hiding it). Against the body layer only, so a unit standing in front of another cannot hide it — geometry occlusion, as the mod's is, not depth sorting. **The return value is part of the fix**: the addon warns "UnitXP_SP3.dll failed to execute" on a falsy result (`UnitXP_SP3_Addon.lua:108-113`), and the dispatcher's fall-through answers the integer 0, which is truthy in Lua — so before this the toggle reported success and changed nothing |

## ClassicAPI — confirmed (open source, `brues-code/ClassicAPI`)

| Area | Status | Notes |
|---|---|---|
| Lua 5.1 syntax (`#`, `%`, `...` as an expression, `0x` hex, `[=[ ]=]`) | done | **not free** — see "The 5.1 syntax backport" below |
| Lua 5.1 *stdlib* (`select`, `coroutine`, `string.reverse`/`match`/`gmatch`, `table.maxn`, …) | blocked, needs a maintainer call | `script/lua50.rs` deliberately nils every one of these so a vanilla addon's own `string.gmatch or string.gfind`-style feature test takes 1.12's real branch — that's a fidelity mechanism for *every* addon, not a ClassicAPI concern. Restoring them in `compat/` (always on) would break that test for addons that never asked for ClassicAPI. Documented in `compat/classic_api.rs`'s own header; not resolved here |
| `UnitGUID`, `UnitTokenFromGUID` | done | `compat/classic_api.rs`, reusing SuperWoW's `guid_token`/`Model::unit` plumbing — a GUID from either round-trips through both |
| `Enum` (`PowerType`, `ItemQuality`, `ItemClass`) | partial | `compat/classic_api/enums.rs`, pure const tables. Only the three groups the installed addons index are built; the modern `Enum` has well over a hundred groups and a constant with the wrong number fails silently at whatever consumes it, so the rest are absent rather than guessed. Values are the **modern** ones — that is what ClassicAPI backports and what addons compare against — which for these three is almost free, since the modern numbering preserved 1.12's: `PowerType.Mana`/`Rage`/`Focus`/`Energy` (0–3) compare correctly against this client's own `UnitPowerType`, and the item classes/qualities line up for every value 1.12 has. **One real collision**: power type 4 is Happiness in 1.12 and ComboPoints upstream, so `UnitPowerType("pet") == Enum.PowerType.ComboPoints` is true for a happy pet. Dropping the name would turn a wrong comparison into one against nil, and 1.12 has no combo-point power type to offer instead (combo points are `GetComboPoints()`), so both names map to 4 and a test pins it. Also carries both spellings where the modern enum renamed a value (`ItemQuality.Standard`/`Common`, `Good`/`Uncommon`) |
| `UnitClassBase`, `UnitRaceBase` | done | `compat/classic_api/unit_extra.rs`. The token half of stock `UnitClass`/`UnitRace`, which later clients split into their own verb — `UnitState.class_file`/`race_file`, already fed. Named here because it is the single highest-frequency ClassicAPI call in the installed set: **33 sites in pfUI**, at file scope, so its absence stopped the addon loading outright. Players only: a creature carries no class row, and answering one would make `UnitClassBase(unit)` truthy for every mob |
| `UnitSubName` | done | `compat/classic_api/unit_extra.rs`, over `UnitState.subtitle` — the `<Stable Master>` line the overhead name and tooltip already draw |
| `UnitIsMinion`, `UnitIsFeignDeath` | done | `compat/classic_api/unit_extra.rs`. `UnitIsMinion` is `UnitState.owner != 0`, the same resolution the `"<token>owner"` grammar uses; `UnitIsFeignDeath` reads `dynamic_flags & 0x20`. Both answer `1`/nil, the 1.12 predicate shape |
| `UnitPower`, `UnitPowerMax` | done | `compat/classic_api/unit_extra.rs`. The later-client spelling of `UnitMana`/`UnitManaMax`, plus an optional `powerType` — and that argument is the whole point: it reads a slot the unit is **not currently on**, which is how pfUI draws a shapeshifted druid's mana while the active slot is energy or rage (`api/unitframes.lua:1601`'s own comment names this as the reason it uses the two-argument form). 1.12 exposes no way to ask, so this needed **new state**: `UnitState::powers`/`max_powers`, all five `UNIT_FIELD_POWER1..5`/`MAXPOWER1..5` slots, fed in `ui_unit.rs` through the *same* `unit_shown_power`/`unit_shown_max_power` getters the existing active-slot pair uses — so the `UNIT_DYNFLAG_DEAD` gate and the rage/happiness display divisors apply identically and cannot drift. An out-of-range `powerType` answers the number 0, not nil: `Enum.PowerType.None` is -1 and `HealthCost` is -2, so a negative index is a real call, and pfUI's own `UnitPower(unitstr, powerType) or 0` shows a caller assuming a number. **Fidelity deviation**: `script/unit/tests.rs`'s `power_bindings_read_the_active_type` previously asserted both were nil as 1.12 verbs they are not. Updated with the reason rather than deleted, the same way `reference_surface.rs` records intentional deviations — and the assertion was replaced with a stronger one, that the new pair answers *exactly* what the stock pair does for the active slot, so `UnitMana` stays the source of truth instead of drifting from a parallel read |
| Focus (`FocusUnit`, `ClearFocus`, the `"focus"`/`"focustarget"` tokens, `PLAYER_FOCUS_CHANGED`, `/focus`, `/clearfocus`) | done | the persistent secondary selection, which 1.12 has no verb, no token and no event for. `compat/classic_api/focus.rs` owns the *state*: the focus is a **GUID** in `Model::focus_guid`, the same shape as SuperWoW's `mouseover_override` and for the same reason — the token has to answer the unit's live health, power and auras, not a frozen copy of the tick `/focus` ran on. `Model::unit` resolves both tokens ahead of the fed-token map so a `FocusUnit`/`ClearFocus` in the current frame wins over the last push, and `unit/mod.rs`'s `classic_api_token_recognised` widens the token check by a `"focus"` *prefix* (so `"focustargettarget"` is recognised and answers nil, exactly as the reference's own `"target"` prefix recognises `"targettargettarget"`). The *data* is the app's: `ui_unit.rs`'s `feed_units` pushes both snapshots and fires their `UNIT_*` edges, `ui_aura.rs`'s `feed_auras` pushes both aura lists and fires `UNIT_AURA` per token, `feed_unit_reach` resolves both for `CheckInteractDistance`/UnitXP_SP3's `distanceBetween`. **No new system and no new `SystemParam`**: each feed already holds the `UiScript` and reads the guid back out of it, so the `UPDATE_ACTIONABLE_CEILING` is unchanged at 5,581 (measured). `feed_units`' gate gained the guid as an input, because focusing a unit that is standing still moves nothing else the gate watches. `PLAYER_FOCUS_CHANGED` is argless and fires only on a real change, assign and clear alike. **Deviation, by design**: a recognised token naming nothing (`/focus` with no target) clears the focus, the later clients' own behaviour; an *unrecognised* token raises `Unknown unit name` through the shared check, as every `Unit*` verb does, rather than silently dropping the focus |
| `/focus` argument grammar | partial, inferred | upstream's `docs/API.md` lists `FocusUnit`/`ClearFocus` and **no slash grammar**; pfUI's `modules/focus.lua` is the only evidence the aliases exist at all ("/focus and /clearfocus live in ClassicAPI's SlashCommandsRegistry now"). Bare `/focus` is the later clients' own meaning — focus the current target — and an argument is read as a *unit token*, the only thing this client can resolve, which is also why pfUI ships its own `/focusname` for names. Registered in `benilla-app`'s `ui_script::manifest::install_focus_slash_commands`, not beside the verbs, for a mechanical reason: the stock `ChatFrame.lua:680` **assigns** `SlashCmdList = { }` and `compat/` installs before FrameXML loads, so an entry made there would be dropped — same position and same reason as SuperWoW's macro-letters patch. `SLASH_FOCUS1` and `SLASH_CLEARFOCUS1` are therefore beyond-1.12 globals that the bare-VM surface test cannot see, which is why they are *not* in `reference_surface.rs`'s exception list (`FocusUnit`/`ClearFocus` are) |
| focus as an *app-side* token (`TargetUnit("focus")`, `CastSpellByName(spell, "focus")`, `/target focus`) | todo | `ui_unit.rs`'s `UnitTokens::resolve` is the app's own token resolver and is a plain `SystemParam` with no reach into the VM, where the focus guid lives, so it has no `"focus"` arm and `reach_tokens()` (which documents exactly what that resolver knows) stays unchanged. Nothing installed needs it: pfUI's `/castfocus` and `/swapfocus` both go through `TargetUnit(UnitGUID("focus"))`, a raw GUID — which is its **own** separate gap, since `UnitTokens::resolve` does not read SuperWoW's GUID-as-unit-id grammar either. Giving the resolver a focus arm means moving the guid app-side into a resource, which costs the request-pattern round trip `FocusUnit` is deliberately avoiding (`/swapfocus` is `FocusUnit("target")` then `TargetUnit(oldFocus)` in one Lua call, and a token resolved after that retarget committed would focus the wrong unit) — not guessed at here |
| `UnitInRange`, `UnitInLineOfSight`, `GetUnitSpeed`, `UnitSpellHaste`, `UnitCreatedBySpell`, `UnitCreatureTypeID` | todo | each needs data no feed supplies, and a **wrong** answer here is worse than an absent one because a caller cannot tell it is wrong: `UnitInRange` is a server-authoritative 40yd party check (not a distance calculation — the real client answers from a flag, and party positions aren't even fed, see the `UnitPosition` row); `UnitInLineOfSight` needs the collision raycast UnitXP's `inSight` also waits on; `GetUnitSpeed` needs per-unit movement-state speed, only the player's is known (`self_movement`); `UnitSpellHaste` has no 1.12 analogue to read (no haste stat exists in 1.12's `UNIT_FIELD`s); `UnitCreatedBySpell` needs `UNIT_CREATED_BY_SPELL`, unfed; `UnitCreatureTypeID` needs the numeric id behind `creature_type_name`, which arrives as a localized string only. Call counts in the installed set are 1–3 each, versus `UnitClassBase`'s 33 |
| Detection (`CLASSIC_API_VERSION`, `INTERFACE_VERSION`, `IsAddOnLoaded("!!!ClassicAPI")`) | deliberately not done | tried and reverted this session: a synthetic always-on addon entry is the real mechanism, but it leaked into enable-state file persistence (wrote `"!!!ClassicAPI: enabled"` into the player's own saved file) and inflated `GetNumAddOns()` for every other addon-lister — fixable, but not worth doing *before* a real namespace baseline exists per this file's own stated rule (a flag with nothing behind it is worse than no flag) |
| `Time.C_Timer.After`/`NewTimer`/`NewTicker` | done | `compat/classic_api.rs`'s `timer` submodule; a `PendingTimer` row per call (`script/model.rs`), drained by `UiScript::tick` against `GetTime()`. `NewTimer`/`NewTicker` return a handle table with `:Cancel()`; a `ReloadUI`/relog (a fresh VM) drops every pending one, matching the reference's own `C_Timer` lifetime. The reusable building block (an id'd, cancellable, `GetTime()`-driven callback row) UnitXP_SP3's deferred `timer` command can reuse rather than building its own |
| `RunNextFrame` | done | `compat/classic_api/timer.rs`'s `install_globals`, a zero-delay `C_Timer.After` row through the same queue — one drain, one place for a scheduling bug to live. pfUI uses it 5 times to defer work out of the handler that triggered it, and it is what broke the moment the addon's frames were driven by input. **It also exposed a real pre-existing bug in `tick.rs`'s `drain_timers`**: the drain empties `model.timers` with `mem::take` before iterating, so a timer armed from inside a callback landed in the emptied vec — and the drain then *assigned* its survivors back, discarding it. A self-rescheduling `After` chain fired exactly once and stopped dead, with nothing logged. Now merged; two tests pin it, and both were checked to fail against the old line (the chain test reported `left: 1, right: 4`) |
| `SetShown` on region leaves | done | `compat/classic_api/frame.rs`. It was Frame-only; pfUI calls it on a **FontString** (`f.group:SetShown(...)`, `api/unitframes.lua:582`). Now installed on all three method tables through the same one-line composition, which is sound because a region does have `Show`/`Hide` of its own: `script::REGION_LEAF_SHARED` registers the visibility four onto each leaf separately (Texture `0x79b580`, FontString `0x79cb70`) rather than hoisting them to the Region map, exactly as the reference does. A test pins that the pair the composition needs is actually on the leaf, so a tidying pass that moves them breaks the test rather than pfUI |
| `ObjectPoolMixin`, `CreateObjectPool`, `TexturePoolMixin`, `CreateTexturePool`, `TexturePool_HideAndClearAnchors` | done | `compat/classic_api/pools.rs` installing `lua/pools.lua`, over the existing `CreateFromMixins`. 1.12 has no pooling at all. **Load-blocking**: pfUI builds its tooltip buff-icon pool at module scope (`modules/tooltip.lua:217`), so the missing global aborted the rest of that module — which is also what left `pfUI.tooltip:Update` undefined and made the tooltip raise on hover. One missing global, two reported errors. The shape worth knowing: `EnumerateActive` returns `pairs(activeObjects)` and that table is keyed **by the object**, so `for icon in pool:EnumerateActive()` binds the object; a version storing objects as array values breaks that loop silently, and a test pins it. The frame, font-string and mask-texture pools and the pool collections are in the same file |
| `Totem`: slot constants + `GetTotemInfo` | partial (constants **inferred**) | `compat/classic_api/totem.rs`. **This deliberately reverses `misc.rs`'s earlier "not built" decision**, not because totem data appeared but because the absence turned out to cost most of pfUI's UI: it keys a table with the four slot constants at module scope, and `pfUI.lua:391` loops its modules with **no `pcall`**, so `table index is nil` aborted the loop and every later module plus the whole skins pass. `GetTotemInfo` answers **no values** — right for every non-shaman and for a shaman with nothing down, the only answer this client has data for, and all three pfUI call sites already guard it. Still wrong for a shaman with totems out, which is this row. `MAX_TOTEMS`/the four slots are the standard Blizzard values but unverified against ClassicAPI source; blast radius is bounded because `GetTotemInfo` always says "none", so the slot numbers only decide which of four colours an empty bar slot takes. `TargetTotem` unbuilt — unreachable rather than broken (pfUI calls `TargetTotem` only from a right-click on an always-empty bar) |
| `EventRegistry`, `CallbackRegistryMixin` | done | `compat/classic_api/callback_registry.rs` installing `lua/callbacks.lua`. The bridge from real frame events into the callback bus; pfUI's new-item tracker is `EventRegistry:RegisterFrameEventAndCallback("BAG_NEW_ITEMS_UPDATED", ...)` (`modules/newitem.lua:60`). The frame-event methods are `EventRegistry`'s, counted per event, and the listener frame's handler reads `(frame, event, ...)`, the second of the two conventions every handler here is called with. A two-event test checks that each event reaches only its own callback |
| `GameTooltip_Hide` | done | `compat/classic_api/tooltip.rs`. A later-client FrameXML helper: `reference/1.12-globals.tsv` lists exactly six `GameTooltip_*` functions and this is not among them. Its purpose is to be passed *by name* as an `OnLeave` handler, which is all five of its call sites in the installed set — and nil there is not a no-op, it raised inside `HookScript` and took the rest of the module with it (`modules/friendnotes.lua:90`). Checked at the same time: `SetItemButtonTexture`/`SetItemButtonCount`, also called by the addons, **are** genuine 1.12 FrameXML globals and need nothing |
| `C_Spell.GetSpellReagents` | done | `compat/classic_api/spell.rs`, over new `SpellLookup::reagents` — `Spell.dbc`'s `Reagent[8]`/`ReagentCount[8]`, which `benilla-formats` already parses (`spells/display.rs:122`, with `catalog_tests.rs` pinning Slow Fall's `(17056, 1)`). Empty columns are dropped at the feed, so `reagents[1]` is the first *real* reagent. Returns an empty table for a spell that needs nothing and **nil** for an unknown id — genuinely different answers, both of which pfUI's `if reagents and reagents[1]` reads correctly (`modules/actionbar.lua:1553`). The subtle part: `spellbook.rs`'s `spell_display` resolves a *known* spell from the book, and a book slot carries no reagent columns — so the book arm now takes reagents from the probe while keeping the book's name/rank/icon. Without that, the spells most likely to be asked about (the ones on your bars) would be exactly the ones wrongly reporting no reagents; a test pins it and was verified to fail otherwise |
| **ClassicAPI tail — the measured remainder** | **4 left of 56** | Re-measured from scratch rather than trusted: of the **153** distinct `C_<Namespace>.<Member>` names grom's addons reference, a fresh VM answered all but **56** — 24 where the namespace existed and the member did not, and **32 where the whole namespace was absent**, which is the half that *raises* rather than returning nil. (The earlier sweep's "46 across 15 namespaces" undercounted, and its own grouping had `C_Spell.UnitCastingInfo` down as missing when it was built.) Fifty are now in, in four commits: `C_ChatInfo`, `C_LossOfControl`, `C_EncodingUtil`, `C_EquipmentSet`, `C_LootHistory`, the seven `C_AddOns` members, five on `C_Spell`, two on `C_SpellBook`, three on `C_Item` and the `C_QuestLog` abandon pair. **Two more went in behind host probes**, each over a DBC 1.12 reads C-side and publishes nowhere: `C_Item.GetItemSetInfo` (the tooltip prints a set block and `GetItemInfo` reports no set at all, so no addon can tell which pieces complete one) and `C_Map.GetAreaTriggerInfo` — pfQuest's own comment says it reads trigger geometry from this "instead of a shipped coordinate table", and the three fields it takes go straight into `pfMap:AddNode`, so the map percentages are the *consumer's* measured shape. The zone resolution is the host's, through the same `zone_uv` law the map window's hover uses, so a trigger lands in the zone the map would name for that point. **The four that remain, each with what it needs:** `C_Item.GetEnchantInfo` and `C_Item.UseAtCursor` (no caller in the corpus beyond the name); `C_FriendList.SetFriendNotes` (1.12 has **no note field on the wire at all** — notes arrived in 2.x — so a note the player typed would live until logout and then be gone, which is worse than a button that does nothing); and `C_BattleNet.SendGameData`, which stays **deliberately absent**: every caller guards it (`_G.C_BattleNet and _G.C_BattleNet.SendGameData or _G.BNSendGameData`), and registering it would claim a BattleNet this client does not have, so the guard is doing exactly its job |
| `select` is nil, and real addons call it | open question, maintainer's call | Evidence for the standing stdlib-restore question in `lua_ext.rs`/`string_methods.rs`, not a new one. `lua50.rs` keeps `select` nil for 1.12 fidelity, and pfUI calls `select(7, GetTotemInfo(id))` in live handlers (`modules/totems.lua:18`, `:32`) — so on a real OctoWoW install, where ClassicAPI backports the 5.1 stdlib, those work and here they raise. Currently unreachable (the totem bar is always empty, see that row), so it costs nothing *today*; it is logged because it is the same decision as the string-metatable deviation and should be settled once, for the whole corpus, rather than per call site. Also confirmed while working here: **`#` does not parse in this VM at all**, so any chunk written for it must use `table.getn` |
| Lua 5.1 stdlib: `select`, `string.match`, `string.gmatch`, `math.fmod`, `math.modf` | done — **decision taken** | `compat/classic_api/stdlib_backport.rs`. This **resolves** the standing open question above, decided by the maintainer on live evidence (pfUI's `modules/marktracking.lua:300` uses `string.match` to parse a raid-target token and raised 8 times in one session). Scoped by **measurement**, not wholesale: these are the only five members any installed addon calls (12/7/5/2/1 sites). Deliberately still absent — `string.reverse`, `strrev`, `table.maxn`, `math.huge`, the hyperbolics, `coroutine`: nothing calls them, and `table.maxn` would fight `lua50.rs`'s `n`-based table library, which is 5.0 semantics this client needs. **Lives in `compat/`, not `lua50.rs`**: the dialect layer keeps describing 1.12 truthfully and compat re-adds what ClassicAPI adds, so a build that drops `compat/` is still strict 1.12. The restored functions are the **real 5.1 originals**, stashed under `lua50::REG_LUA51_PREFIX` before nil-ing — nothing is reimplemented, because a hand-rolled `string.match` would be a second, subtly different pattern engine, and a test proves the genuine one is in place (position captures, the non-greedy `-` quantifier). **Accepted cost, stated plainly**: an addon writing `if string.gmatch then` now takes the modern branch — which on this server, with ClassicAPI loaded, is the correct answer. Four fidelity gates updated rather than relaxed: `lua50.rs`'s own test now asserts the dialect still lists these on `REMOVED` *and* that they are reachable in the finished VM, so "compat restores it" is not licence for the dialect to stop removing it |
| `SetOwner: unknown anchor 'BOTTOMRIGHT'` | **unexplained — diagnostic added** | 566 occurrences in one live session, the loudest line in the log by 20×, and the cause is **not yet known**. Ruled out: every `SetOwner` call site in every installed addon `.lua` and `.xml` passes a valid `ANCHOR_*` string (verified with a paren-matching scan, after a naive regex truncated nested calls and gave a false reading); `script/tooltip/verbs.rs` does no prefix-stripping, matching the full uppercased name; and it does **not** reproduce under the addon harness, so it needs real in-world hovering. It is a *warning*, not an error — the anchor falls back to `ANCHOR_LEFT` and the tooltip still draws, just anchored wrongly. The warning now names the **owner frame**, which distinguishes an addon caller from the stock FrameXML off the player's patch chain; the next session log should identify it. Note `"ANCHOR_TOP"` (`pfUI/modules/mapreveal.lua:44`) and `"NONE"` (`modules/buffwatch.lua:117`) are separately invalid in 1.12 — the reference has nine anchor modes and neither is among them — so defaulting those to Left matches the reference's own silent behaviour |
| colour getters return a `ColorMixin`, not a tuple | fixed | `C_UnitAuras.GetAuraDispelTypeColor` returned `(r, g, b)`, but pfUI's line is `GetAuraDispelTypeColor(dtype or ""):GetRGBA()` (`api/unitframes.lua:1778`) — upstream's return *is* an object, so a tuple raises rather than merely reading awkwardly. Both it and `C_ClassColor.GetClassColor` now build through the real `CreateColor` (`color_mixin.rs`'s `color_object`), which fetches the global at call time rather than holding a `Function` handle, so install order inside this directory stays irrelevant. `GetClassColor` previously hand-rolled a shell carrying two formatters — enough for the `:WrapTextInColorCode` calls pfUI makes, latent for `:GetRGBA()`. Building a fresh object also settles that shell's own stated objection to a mixin (mutating a shared class colour would edit FrameXML's row): the `r`/`g`/`b` are copies, pinned by test |
| State (bare globals) | partial | `compat/classic_api/state.rs` + new per-tick posture plumbing: `SelfMovement` (`script/model.rs`), `UiScript::set_self_movement` (`script/self_movement.rs`), fed by `ui_unit::feed_self_movement` from the mover's movement flags (swim, fall), the descriptor (mount display id, `UNIT_FIELD_BYTES_2` form byte) and the area pass's own indoor down-ray. 1.12's Lua can reach none of these at all, so this is new engine data, not a wrapper. Done: `IsSwimming`, `IsMounted`, `IsIndoors`, `IsOutdoors`, `IsFalling`, `GetShapeshiftFormID`, and `IsInGroup`/`IsInRaid` (read the party/raid roster, the same authority `GetNumPartyMembers`/`GetNumRaidMembers` answer from — not duplicated into the posture snapshot). Not built, each for a stated reason in that file's header: `IsStealthed`/`GetSheathState`/`IsAssistingRitual` (no engine state tracks any of the three), `GetMirrorTimerInfo`/`GetMirrorTimerProgress` (benilla's mirror timers are event-only — `ui_mirror.rs` fires `MIRROR_TIMER_START`/`_PAUSE`/`_STOP` and keeps no queryable snapshot), `Dismount`/`CancelShapeshiftForm` (actions; vanilla cancels a form by re-casting its spell, and the engine knows the form *index*, not the spell behind it). Cost: `UPDATE_ACTIONABLE_CEILING` +3, cited in `game_plugins.rs`. **This same plumbing unblocks SuperWoW's own lowercase-initial `IsSwimming`/`IsMounted`/`isIndoors` siblings** (its "New functions" row above) — a later pass can wire those to `SelfMovement` directly instead of building anything |
| A **non-player** aura's `duration` / `expirationTime` | done | `crates/benilla-app/src/ui_aura.rs`'s `OtherAuraDurations`: a `(unit guid, spell id)` table stamped by `spell/net.rs`'s `on_spell_go`, joined into every other unit's aura list at the feed. **This was the hole behind "no debuff timers on the target frame".** pfUI-for-ClassicAPI reads its unit-frame timers straight off `C_UnitAuras.UnitAuraBySlot`'s `duration`/`expirationTime` (`api/unitframes.lua:1680,1788`) rather than through libdebuff — its own header says the plumbing "now runs on ClassicAPI's C_UnitAuras (which provides sourceUnit/sourceGUID and **non-player expirationTime**)" and libdebuff's `UnitDebuff`/`UnitOwnDebuff` survive only as adapters over it. So libdebuff could be tracking perfectly (it was: `libdebuff_all_auras` held rows) and the icons still draw no sweep, because the number they read came from us and we answered 0. There is no packet to answer from: `SMSG_UPDATE_AURA_DURATION` is self-only and `SMSG_SET_EXTRA_AURA_INFO`, which carries a caster's durations on others, is a 2.0 opcode. It is learned instead from the GO that applies the aura — which this client sees natively, with the apply instant being the packet's own arrival rather than a combat-log line to parse. Length comes from the same `ui_cast_events::aura_duration_ms` behind nampower's `arg8` and `GetSpellDuration`, so the three cannot disagree, and its `0` (permanent, no row, or a combo-point/level-scaled row — the `todo` row above) stamps nothing, leaving the icon timerless rather than counting to the wrong moment. The join is driven by the unit's own `UNIT_FIELD_AURA`, so a stamp for an aura the target resisted is never read, and a stamp that has run out reports nothing rather than a negative remainder. Not covered, by construction: an aura already on a unit before we streamed it, and one applied out of our range — no GO, no timer, which is what the mods this stands in for also do |
| UnitAuras (`C_UnitAuras`) | done | `compat/classic_api/unit_auras.rs`, modern named-table/slot shape over the same `AuraState` list the stock `UnitBuff`/`UnitDebuff`/`GetPlayerBuff` already read (including this session's SuperWoW spell-id extension). `GetAuraDataByIndex`, `GetBuffDataByIndex`, `GetDebuffDataByIndex`, `GetAuraDataBySlot`, `UnitAuraBySlot`, `GetAuraSlots`, `GetUnitAuras`, `GetUnitAuraBySpellID`, `GetPlayerAuraBySpellID`, `GetAuraDataBySpellName`, `GetAuraDispelTypeColor`, and the positional `UnitAura`/`UnitBuff`/`UnitDebuff` siblings. `RegisterComboDuration`/`RegisterAuraDurationModifierByTrigger` accept and discard: they are addon-side registration hooks with no 1.12 data behind them and nothing here would ever read the registration |
| Spell (`C_Spell`) | partial | `compat/classic_api/spell.rs`, spell-id-first: `DoesSpellExist`, `GetSpellName`, `GetSpellTexture`, `GetSpellSubtext`, `GetSpellInfo` (named table), `IsSpellPassive`, `IsSpellKnown`, `IsCurrentSpell`, `GetSpellCooldown`, `IsSpellUsable`, `GetSchoolString` (+ the seven `SCHOOL_MASK_*` constants), `CanDualWield`, `CastAtCursor`, `CastAtUnit`, `CancelSpellByID`. **The five display getters answer for any shipped spell**, not just the player's own ~200: `script/spellbook.rs`'s `spell_display` reads the book first (it carries the live icon substitutions) and falls back to the host's `Spell.dbc` probe for every other id — the fix for pfUI's `api/unitframes.lua:42`, which keys a predict table on `strlower(GetSpellTexture(774))` at file scope on every class. The probe carries only name/rank/icon, so the predicates below it (`IsSpellPassive`, `IsSpellKnown`, `IsCurrentSpell`, `GetSpellCooldown`) still read the book alone, which is the right source for those four. `IsSpellUsable(id|name)` is the exception: it answers the same usable-walk feed the nampower row below describes, as two **booleans** (`isUsable, insufficientPower`, upstream's own shape, and what its caller hands to `SetShown`), because upstream's list of what makes a spell unusable is "hasn't learned it, lacks mana or reagents, reactive conditions haven't been met" and not cooldown. It takes a name as well as an id: pfUI's reactive indicator passes one (`modules/nampower.lua:130`). The rest of the namespace's ~30 functions (`GetSpellDescription`, `GetSpellPowerCost`, `GetSpellReagents`, `GetSpellEffectInfo`, the range/harm/helpful predicates, `UnitCastingInfo`/`UnitChannelInfo`, `GetSpellLevelInfo`, …) are unstarted: each needs a `SpellDisplay` column the probe does not carry, and widening `SpellLookup` field by field is the route, with a reason each time |
| Spell — the per-unit cast feed (`C_Spell.UnitCastingInfo`, `UnitChannelInfo`, `CastingInfo`, `ChannelInfo`) | partial — **the feed is built; the `UNIT_SPELLCAST_*` events that drive pfUI's bars are not** | Split out of the `C_Spell` row above rather than folded into it, because this half is a live feed rather than a getter over data already in hand, and because what it does *not* yet reach is worth a row of its own. This closes four of the "ClassicAPI tail" row's 46 measured members — the three it filed under "needs a live feed" for cast state, plus `CastingInfo`, which upstream lists in the same breath (`docs/classic-api-functions.md`, the Spell section) and which is `UnitCastingInfo("player")` exactly. **Built**: `compat/classic_api/spell.rs`'s `cast_info` over `Model::unit_cast`, fed from `benilla-app`'s `ui_cast_events.rs` ([`CastWindows`]), which folds the **same queue of wire edges** that already raises SuperWoW's `UNIT_CASTEVENT` — `SMSG_SPELL_START`, `SMSG_SPELL_GO`, `SMSG_SPELL_FAILED_OTHER`, `MSG_CHANNEL_START`, plus three state-only edges added here (`SMSG_SPELL_DELAYED` pushback, `MSG_CHANNEL_UPDATE`, and `inflight.rs`'s local Esc/move cancel, none of which is one of the wiki's six `UNIT_CASTEVENT` words, so each folds state and fires nothing). One queue, not two: an addon woken by `UNIT_CASTEVENT` polls `C_Spell` for the timing the event does not carry (pfUI, `modules/nameplates.lua:648-656`), and each row's state is pushed to the VM *before* its own event fires so the two cannot contradict each other — `the_event_and_the_window_agree_inside_the_handler_the_event_woke` is that property, and it caught a real one-tick-stale bug on the way in. **Keyed by caster GUID, deliberately not a `UnitState` field**: tokens are a naming layer that moves under units, and a cast carried on `"target"`'s snapshot would hand the next target the old one's half-finished bar. A read folds token -> GUID through `Model::unit`, so every token spelling this client answers (stock, a raw SuperWoW GUID string, `"mark<n>"`, `"<base>owner"`, ClassicAPI's `"focus"`, `nameplate<N>`) reads the right window for free. **Units**: `startMs`/`endMs` are **milliseconds** on `GetTime()`'s clock, stamped at the drain — the same place and frame `ui_cast.rs` stamps the stock bar's `SPELLCAST_START`, so pfUI's bar and `CastingBarFrame` start on the same millisecond. The two verbs are disjoint (a channel answers only `UnitChannelInfo`), and the shapes differ by one field: `castID` exists for a cast and not for a channel, so `spellID` is the 9th return and the 8th respectively — both of pfUI's destructurings (`modules/nameplates.lua:83`/`:86`) are transcribed verbatim as the test, in `script/tests/cast_info.rs`, because a positional shape is only correct relative to the code that reads it. **Not backed, left nil rather than guessed** (each with its reason in `cast_info`'s doc): `isTradeskill` — 1.12 has no tradeskill column in `Spell.dbc` and no wire bit, so pfUI's queued-craft bar merge simply does not engage; `castID` — 1.12 carries no per-cast identifier anywhere; `notInterruptible` — no such flag exists in the client, in `Spell.dbc` or on the wire, and nil reads as false, which is what every 1.12 cast is; return slot 10 of the cast form — upstream puts something there (pfUI skips exactly one slot to reach `delayMs` at 11) and nothing in this tree says what. `text` (slot 2) answers as `name`; the one per-cast string the reference does spell differently is the stock channel bar's `CHANNELING` word, which is an argument of `SPELLCAST_CHANNEL_START` for the local player, not a per-unit field, and no consumer reads slot 2. `delayMs` (slot 11) **is** backed, from the accumulated `SMSG_SPELL_DELAYED` total. **Another unit's channel is not reachable** and is reported as nothing rather than faked: `MSG_CHANNEL_START`/`UPDATE` carry no caster and vmangos sends them to the caster alone, so only the local player's channel has a window. `UNIT_FIELD_CHANNEL_SPELL` (field 144, public) does name *which* spell another unit is channelling, but carries no start and no length, and a bar with an invented timer is worse than no bar — that field plus a `SpellDuration.dbc` column, with the 0 -> id edge as the start and an explicit nothing for a channel already running when the unit streamed in, is the measured route if it is ever wanted. **What this does not finish**: pfUI's cast bars are driven by ClassicAPI's `UNIT_SPELLCAST_*` token events, which benilla fires none of (the row below costs the per-`nameplate<N>` half; the stock `player`/`target`/`focus` half is equally unbuilt). Without them `modules/castbar.lua` stamps a bar only from its `PLAYER_TARGET_CHANGED`/`PLAYER_FOCUS_CHANGED` re-poll (`:340`) — so **a mob already mid-cast when you target it does now show a correct, correctly-timed bar, and one that starts casting while already targeted does not**; the player's own `pfPlayerCastbar` never stamps at all, since `arg1 == "player"` events are its only way in. Nameplates are the same shape: `modules/nameplates.lua:602` seeds `castState[guid]` from `PollCastInfo` at `NAME_PLATE_UNIT_ADDED`, so a plate that spawns on a casting mob draws its bar, while `:655`'s per-cast seed waits on the event. The feed was the blocking half (the row below records that an event with nothing to read behind it "would fire into a handler that learns nothing"); the events are now the whole remainder, and `C_Spell` is no longer what blocks them |
| Spell — the `UNIT_SPELLCAST_*` token events | done | **The other half of the row above, and the half pfUI's cast bars are actually driven by.** The feed answered *what* a unit is casting; nothing told an addon *when*, so `modules/castbar.lua` could only stamp a bar from its `PLAYER_TARGET_CHANGED`/`PLAYER_FOCUS_CHANGED` re-poll and `pfPlayerCastbar` never stamped at all. Built in `benilla-ui`'s new `script/cast_events.rs` (`UiScript::fire_unit_spellcast`, the fan-out and the arguments) plus `benilla-app`'s `ui_cast_events.rs` (`CastEdge::token_events`, which edge raises which event), fired by the existing `drain_cast_edges` off the **same queue of wire edges** that already raises `UNIT_CASTEVENT` and folds the windows — so an addon woken by an event and polling `C_Spell` in that handler cannot be told two different things. **Built: nine events.** `_START` (`SMSG_SPELL_START`), `_CHANNEL_START` (`MSG_CHANNEL_START`), `_SUCCEEDED` + `_STOP` (`SMSG_SPELL_GO`), `_INTERRUPTED` + `_STOP` (`SMSG_SPELL_FAILED_OTHER`, and the local Esc/move abort), `_FAILED` + `_STOP` (a failing `SMSG_CAST_RESULT`), `_DELAYED` (`SMSG_SPELL_DELAYED`), `_CHANNEL_UPDATE` and `_CHANNEL_STOP` (`MSG_CHANNEL_UPDATE`, split on its remaining time at 0). **Each is the stock bar's own word for the same packet** — the mapping is `ui_cast.rs`'s `CastBarEdge` one for one, which is the strongest available statement that `pfPlayerCastbar` and `CastingBarFrame` cannot tell two stories about one cast; `every_token_event_is_the_stock_bars_own_word_for_the_same_packet` is that table. The millisecond claim is the two drains' shared frame clock: both are in `UnitFeed`, both stamp off `script.now()`, and `the_players_bar_walks_start_pushback_and_stop_in_step_with_the_stock_bar` interleaves `SPELLCAST_START@100.000` with pfUI's own `startTime` of `100000` to show it. **`arg1..arg5` are `(unit, castGUID, spellID, name, rank)`**, taken from the consumer's own comment (`modules/castbar.lua:354`) and its reads (`arg5` → the bar's rank label at `:357`/`:102-107`, `arg3` → the craft counter at `:370`; the nameplate module reads `arg1` alone behind `strfind(arg1, "^nameplate")`). `arg2` is **nil** — 1.12 has no per-cast identifier anywhere, the same reason `UnitCastingInfo`'s `castID` is nil, and the two must agree. Name and rank come from the one `spell_display` body `C_Spell.GetSpellName`/`GetSpellSubtext` read, because pfUI *prefers* `arg5` over its own `GetSpellSubtext` fallback and two sources would print two ranks. All five slots are pushed on every fire, nil included: the handler is called positionally too, so a short push is a shorter event to anything reading `...`. **The per-token/per-GUID mismatch, which is the whole design.** A cast is per-GUID; these events are per-token; one mob can be `target` *and* `nameplate3` *and* `focus` at once and each drives a different frame, so a new `Model::tokens_for_guid` answers **every** live token and the fan-out fires once per token — `token_for_guid` (`UnitTokenFromGUID`'s singular) returns whichever the map walk reaches first, and firing under that one leaves whichever bar lost the coin flip permanently blank (`one_cast_fires_once_per_live_token_that_names_its_caster` fails with exactly one token when collapsed). The set is the **pushed token keys** only — `player`, `target`, `targettarget`, the focus pair, `mouseover`, `npc`, party/raid/pet, `nameplate<N>` and its target — deliberately not the derived spellings `Model::unit` also resolves (a raw 16-hex GUID, `mark<n>`, `<base>owner`): those are how a *caller* spells a unit it already holds, nothing registers a handler keyed on one, and fanning every edge across `mark1..8` plus an `owner` form per base would multiply the dispatch for no reader. Tokens resolve at **fire** time, not start time, which is what makes token loss safe: retarget off a casting mob and its `STOP` has no `target` to fire under, so the new target's bar survives the old cast ending. **Nothing fires on token *acquisition*** — pfUI already covers that itself (`castbar.lua:343`'s re-poll, `nameplates.lua:602`'s `NAME_PLATE_UNIT_ADDED` seed), so a synthetic start there would both duplicate it and be an event with no wire edge behind it. **Two orderings are read off the consumer, not guessed.** (1) A failing word always comes **before** its `STOP`: `ClearBar(cb, failed)` paints the cancelled-cast red flash only if `wasActive = cb.endTime ~= nil` (`:25`), and a plain `STOP` first nils `endTime` so the flash never paints — reversing the pair makes `failcolor` nil, verified. Both must fire, because the nameplate module registers `_STOP` and *not* the failing pair (`nameplates.lua:506-507`) and that is its only way to clear `castState[guid]`; without it an interrupted mob's plate bar runs to the cast's original end. (2) Events are **event-major, not token-major**, so when one unit answers two of a consumer's tokens (self-targeted: `player` and `target`, and pfUI's target bar handles both through its `UnitIsUnit(unit, "player")` leg) the failing word reaches that bar before any `STOP`. **Gating: `folded` — the window fold's own return — for every edge**, so events and windows are one state machine. A `START` fires exactly when a window opened, which means `Start { window: false }` (`opens_cast_bar`'s verdict, the *same* body `spell_start` uses for `SPELLCAST_START`) raises no token start, so Auto Shot's mid-Aimed-Shot `SMSG_SPELL_START` neither opens a bar nor reaps one; a terminal fires exactly when a window closed, which de-duplicates the `SMSG_CAST_RESULT`/`SMSG_SPELL_FAILED_OTHER` pair and the abort/FAILED_OTHER pair for free; and a pre-start rejection naming some *other* spell folds nothing, so it cannot reach in and wipe the bar of the cast actually running (pfUI's `ClearBar` has no way to tell which spell an event is about). **Two pre-existing window bugs this surfaced and closed.** (a) A failing `SMSG_CAST_RESULT` pushed no edge at all, so a cast the server killed with nothing but that packet — a mid-cast deselect, vmangos `HandleSetSelectionOpcode` → `Spell::cancel` → `SendCastResult(INTERRUPTED)` — kept reporting as live to its original end: a bar that starts and never ends. Now `CastEdge::ResultFail`, queued inside `cast_result` beside the `CastBarEdge::Failed` it mirrors. It raises **no** `UNIT_CASTEVENT`: that row sources FAIL from `SMSG_SPELL_FAILED_OTHER` alone, both packets reach us for one interrupted cast of our own, and doubling a word an addon counts to answer an unsettled question about the real hook would be worse than leaving it. (b) `prune` ran unconditionally before the rows, and a completed cast's `SMSG_SPELL_GO` lands within a frame of its window's own end *either side of it* (the end is `our START receipt + cast time`, the GO is sent at `server START + cast time`), so the GO found nothing to close and `_STOP` fired on a coin flip. `CastEventFeed::reprieve` now spares a window whose resolution is already in this tick's queue, keyed on the spell id like every other removal here, so the expiry sweep still means exactly what it says — a resolution that never came. **Not built, each with its reason.** `UNIT_SPELLCAST_SENT` — it fires at the client's own send, not off a packet, and no addon in the corpus registers it: a new producer in `cast_send.rs` for no reader. No `_STOP` for a window the expiry sweep *does* take (caster despawned, packet for a unit that left streaming range): both consumers end a bar at its own nominal end with no event (`castbar.lua:286-289`, `nameplates.lua:106`), and such a caster is typically named by no token to fire under anyway. No `_CHANNEL_STOP` when a cast `START` replaces a live channel — pfUI's `START` arm re-stamps and its nameplate arm overwrites, so the transition needs no announcement. `_SUCCEEDED` is fired for conformance, not for an effect that can be shown here: its only consumer is pfUI's craft counter, reachable only through `isTradeskill`, which 1.12 has no column for and the feed answers nil for by design (`merged` is asserted nil in the timing test). One **measured divergence left open**: the stock channel bar applies one gate the window does not (`0x6e7550`, `AttributesEx3 & 0x2000`), and it is unreachable — `benilla-formats`' `spells/display.rs:363-367` records that exactly two spells carry the bit, Blood Siphon 24322/24323, neither player-castable, and `MSG_CHANNEL_START` reaches us for the local player's own channel alone. The other arm of that gate (no `Spell.dbc` row) is invisible rather than divergent: a window whose id nothing can name makes `cast_info` answer nil, so no bar is drawn either way. **This also closes the cast half of the per-`nameplate<N>` row below**, which recorded the cast pair as blocked on `C_Spell.UnitCastingInfo`; that is built, the plate tokens do now receive `_START`/`_CHANNEL_START`/`_STOP`/`_CHANNEL_STOP`, and `a_nameplates_token_gets_the_cast_pair_its_module_registers_and_the_stop_that_clears_it` runs that module's transcribed arms. `UNIT_AURA`/`UNIT_FLAGS` per plate stay as that row leaves them. **Evidence**: `benilla-ui`'s `script/tests/cast_info.rs` for the fan-out and the five arguments, and `ui_cast_events.rs`'s own tests for the sequences — the latter transcribe pfUI's `ClearBar`/`StampBar`/`RefreshBar`/`OnUpdate` and its whole `OnEvent` body (`castbar.lua:24-39`, `:89-144`, `:148-175`, `:250-306`, `:340-420`) verbatim and run them against the real fold with both drains in one app, because an event's contract is only correct relative to the code that handles it. **Ambiguity cost: zero, measured.** `Update (actionable)` is 5581 against a ceiling of 5581, unmoved, and `PostUpdate` 466 — no new system (the work is inside the existing VM-holding `drain_cast_edges`, which `WOW_AMBIGUITY_DUMP=1` on the ratchet test, grepped for `drain_cast_edges`, puts at 0 pairs, being wholly in the VM-only explained bucket), no new `SystemParam` on it (the token set and `spell_display` are both reached through `UiScript`, on the far side of the boundary), and the one new app-side param — `Reply`'s `ResMut<CastEventFeed>` — is on `on_cast_result`, a `net_handler` one-shot that is not in `Update` at all (the same dump greps to 0 for it too). No new `benilla-app` file, so `ui_script_wall`'s game count stays at its pre-existing 43. No new bare Lua globals, so `reference_surface.rs` is untouched; the nine event names are modern and absent from `reference/1.12-events.tsv`, so `event_shape_gate` skips them as it does `UNIT_CASTEVENT` and the `NAME_PLATE_*` three. Harness unchanged at 13/13 load clean, 13/13 session start, 13/13 UI probe, 10/13 survived use — it drives no world, so no cast packet ever arrives and it cannot see this feature at all. |
| SpellBook (`C_SpellBook`) | partial | `compat/classic_api/spellbook.rs`: `FindSpellBookSlotByID`, `GetSpellBookItemInfo` (named table), `GetNumSpellBookSkillLines`, `GetSpellBookSkillLineInfo`, `GetSpellBookItemSkillLineIndex`. The remaining ~14 (`GetSkillLineIndexByID`, `GetSpellBookItemCastCount`, the loss-of-control pair, `IsClassTalentSpellBookItem`, `ContainsAnyDisenchantSpell`, `GetSpellLevelLearned`, `GetCurrentLevelSpells`, `GetPlayerSpellsByAura`, the skill-line name/rank getters, the auto-attack predicates) are unstarted; some have no 1.12 equivalent concept at all (modern "class talent" vs 1.12's talent tabs, loss-of-control as distinct from 1.12's CC) |
| ColorUtil (`C_ColorUtil`) | done | `compat/classic_api/color_util.rs`, all 8. The only namespace here with nothing to wrap: pure colour maths (RGB↔HSV↔HSL, achromatic input answering the upstream's own `h == -1` sentinel) plus the `|cAARRGGBB…|r` escape builders, which is 1.12's own format |
| ClassColor (`C_ClassColor`) | done | `compat/classic_api/class_color.rs`. Reads FrameXML's own `RAID_CLASS_COLORS` (`Fonts.xml`, off the player's chain) at call time rather than carrying a second copy of the nine colours that could drift from it; nil before FrameXML loads and for an unknown token. The returned table is the `r`/`g`/`b` fields every caller reads plus `GenerateHexColor`/`WrapTextInColorCode` — the two `ColorMixin` methods that are pure formatting over those fields. The mutating rest of `ColorMixin` (`SetRGBA`, `IsEqualTo`, …) is deliberately absent: a caller mutating a shared class colour would be editing FrameXML's own table |
| Expansion | done | `compat/classic_api/expansion.rs`: `GetClassicExpansionLevel` (0, `LE_EXPANSION_CLASSIC`) and the two comparisons. Constants by design — a fork targeting a later era changes the one constant, not three functions |
| Input | partial | `compat/classic_api/input.rs`: the six `Is{Left,Right}{Shift,Control,Alt}KeyDown` plus `IsModifierKeyDown`. **Each side of a pair answers the combined bit**: `Model::modifiers` is one `(shift, ctrl, alt)` triple (what the stock sideless `IsShiftKeyDown` family reads) and 1.12 exposes no sided getter, so there is no sided state to report — which is what ClassicAPI itself does on a client that cannot tell them apart, rather than fabricating `false` for one half. Not built: `IsMouseButtonDown` (the only press state is `Model::mouse_down_on`, which the pointer layer fills *only* for a press that landed on a frame — a world press would read as not-down, wrong more often than right) and `GetMouseButtonClicked` (wants the button that triggered the running handler; dispatch passes it to `OnClick` as an argument and keeps no ambient current-event button) |
| Lua | partial, by design | `compat/classic_api/lua_ext.rs`: `table.count`, `Mixin`, `CreateFromMixins`, `strreplace`. Only names 1.12 has in neither library nor global, so nothing `lua50.rs` nils gets un-nilled and no addon's `string.gmatch or string.gfind` feature test changes answer — the stdlib-restore question stays the maintainer's call (that file's header, and this table's own Lua-5.1-stdlib row above). A test in that file asserts `select`/`coroutine`/`string.reverse`/`string.gmatch`/`table.maxn` are all still nil, plus `strrev` — which ClassicAPI does provide, but `tests/stdlib.rs`'s `the_rest_of_the_bare_globals` already pins nil for the same era-feature-detection reason, so adding it is that same maintainer call rather than a separate one — so a later pass can't restore any of them by accident. `strsplit`/`strjoin`/`trim`/`wipe` already exist as benilla globals for unrelated TurtleWoW-FrameXML reasons and are not re-registered |
| Currency (`C_CurrencyInfo`) | done, delegating | `compat/classic_api/misc.rs`. `GetCoinTextureString` is a *FrameXML* function in 1.12 (`MoneyFrame.lua`), loaded off the player's chain after this installs — so the bare global is left to FrameXML (a Rust copy would be both a second source of truth and dead, since FrameXML's would overwrite it) and `C_CurrencyInfo.GetCoinTextureString` reads that global at call time, forwarding the optional font height. Answers nil before FrameXML has loaded |
| Events | partial | `compat/classic_api/misc.rs`. `GetFramesRegisteredForEvent` is real: the registry's own list in registration order, which is also the order `fire_event` walks, and an empty table (never nil) for an unregistered event so `getn` is always safe. `C_EventUtils.IsEventValid` answers from `reference/1.12-event-catalog.tsv`, compiled in, and the events the three libraries add as this client emits them |
| System | partial | `compat/classic_api/misc.rs`. `GetPhysicalScreenSize` answers the UI screen rect's size, with a stated deviation: modern WoW returns true *device* pixels, where this is the logical rect the host pushes through `set_screen_size` — the two differ under a non-1 UI scale or DPI factor, which this crate cannot see. `CopyToClipboard` not built: `benilla-ui` is deliberately engine-free (no windowing, no OS handles) and a clipboard is an OS capability; the workspace's `arboard` sits behind the app's dev tooling, so reaching it means a new host-callback seam through `Model`, which is plumbing rather than a binding |
| Combat | partial | `compat/classic_api/misc.rs`. `InCombatLockdown()` → always `false`, and that is the honest answer rather than a stub: the lockdown exists on modern clients to refuse secure-frame edits mid-combat and 1.12 has no secure-template system at all, so nothing here is ever locked down. `StartAttack`/`StopAttack` deliberately not added here — they are 1.12's *own* verbs that benilla hasn't built yet, so registering them from `compat/` would put a stock gap in the wrong layer and hide it from the reference-surface accounting |
| Class, Totem, Tracking, Instance | todo, blocked | `FillLocalizedClassList`: the nine localized class names are DBC-resolved app-side (`benilla-app`'s `ui_unit::class_names`) and `benilla-ui` deliberately holds no DBC — the player's own class reaches it through `PlayerRecord`, but not all nine, so this needs a feed like `SelfMovement`'s, not a binding. `Totem` (4 functions): no totem state exists in the model at all; 1.12's own totem bar is unbuilt, so there is nothing to wrap. `Tracking` (3): `Model::tracking` is the one *active* tracking aura (behind the stock `GetTrackingTexture`), not the enumerable list of known tracking spells these index into. `GetInstanceInfo`: `script/instance.rs` feeds only the instance *type*; the modern tuple also wants the instance name, difficulty index and name, and max players — none tracked, and the name would have to be guessed from zone text |
| Hooks (`hooksecurefunc`) | done | `compat/classic_api/hooks.rs`, both documented forms (over a global, over a table field). Pure Lua machinery, no game state. The contract it keeps, each covered by its own test: the original runs first with the caller's arguments; **the original's return values pass through untouched** and the hook's are discarded; a hook that errors has its error recorded (`Model::record_script_error`) and the original's returns still come back, while the *original's* own error still propagates; and hooking twice **chains** in install order rather than replacing. A name holding no function is a silent no-op — the reference raises, but an addon written against a client that has the verb it meant to hook is the common case here and taking its UI down over a missing one would be worse. The original and hook live in the Lua registry, since this crate holds no persistent `Function` handle. **Corrected 2026-11-02, and it had been silently eating the form that matters most**: the table arm read the field with `raw_get`, reasoning that a field reached only through a metatable was not that table's to replace. A widget carries none of its own methods — they live on the shared class table its metatable's `__index` names (`object.rs`'s `frame_meta_for`) — so `hooksecurefunc(frame, "SetAlpha", cb)` found nothing and armed nothing, measured as **0 fires across 2 calls** while the plain-table and global forms fired correctly. That is not a corner: the two-argument form exists for widgets, and **29 files in grom's corpus use it**. The reference reads `table[name]` plainly and assigns back, which *shadows* the class method for that one object; ours now does the same (read through `__index`, write raw onto the host, which frames have no `__newindex` to care about). The symptom it was causing: grom's unit frame strobing whenever Cinematic was on — `Cinematic/Frames.lua:459` hooks each pfUI frame's own `SetAlpha` precisely so it can **follow** pfUI's out-of-combat fade instead of fighting it, and with the hook unarmed the two wrote a different alpha to the same frame on alternating frames. Corpus roster byte-identical with the 29 files' hooks armed |
| Frame (widget methods) | partial | `compat/classic_api/frame.rs`. These are **methods, not globals**, written straight into the stock class method tables (`__benilla_frame_methods` and the two region leaves) — `object.rs`'s `frame_meta_for` *links* those tables rather than copying them ("a later write to a table shows through"), so a late install from `compat/` reaches every widget already made and every one made later. Built: `SetShown`, `GetSize`/`SetSize`, `GetRect`, `SetFormattedText` (FontString), `HookScript`, `IsEventRegistered`, `GetEffectiveAlpha`, and `SetAttribute`/`SetAttributeNoHandler`/`GetAttribute`/`ClearAttribute`. The geometry/visibility/text ones are composed from the stock verbs as a Lua chunk, so they reuse the stock resolution exactly instead of duplicating it in Rust — note the chunks return a function rather than reading `...`, since this VM is 1.12's Lua **5.0** where `...` is a parameter-list token only, never an expression. Skipped, each with the reason in that file's header: the **mask** and **atlas** families (benilla's UI quad carries one texture and a UV rect — no mask slot, no atlas registry; needs a render-path feature first), the **secure-template** family (`RegisterStateDriver`, `RegisterUnitWatch`, `SecureCmdOptionParse`, `SecureButton_*`, … — modern restricted execution, which 1.12 has no equivalent of; `SetAttribute`/`GetAttribute` ARE built because stripped of secure semantics they are just a per-frame key/value store, and that much is honest, but the drivers that *watch* attributes are the actual subsystem and are not), the **per-line** text-measurement getters (`GetNumLines`, `GetWrappedWidth`, `IsTruncated`, … — need per-line layout facts the host measurer is not asked for today; `measure.rs` answers one whole-string width/height). **`GetStringHeight` was on that skipped list and has been built**, because the blanket reason did not apply to it: the whole-string height is the other half of the number `GetStringWidth` already reads, so `measure::current_measure` now owns the staleness rule for both and the method is a read, not a new host question. AceGUI-3.0 calls it **unguarded** (`AceGUIWidget-Label.lua:54` `height = label:GetStringHeight()`; `AceGUIWidget-CheckBox.lua:90,210` `self:SetHeight(28 + self.desc:GetStringHeight())`), so a nil method there raises and takes the library's own zero-height fallback with it. **Correction, and it matters:** those are the `Libs/` (Mainline), `2.4.3/` and `3.3.5/` library trees AI_VoiceOver ships — **not** the `1.12/` tree its TOC actually loads, which reads `label:GetHeight()` instead and has had every one-argument `SetPoint` rewritten besides. This method is therefore ClassicAPI **parity surface**, not the fix for anything on this install, and the earlier claim here that it explained "can't see the VoiceOver options" was wrong. That symptom was **ours and elsewhere**: the ScrollFrame child re-anchor replaced the child's whole anchor list where 1.12's `SetPoint` merges one point into it, so AceGUI's `TOPLEFT`/`TOPRIGHT`-authored scroll child lost the half that gave it a width and resolved to no rect — and nothing below it resolved either. Fixed in `layout.rs`'s `set_frame_anchored`; measured through the same probe, which went from every node under the scroll child answering `GetLeft() == nil` to a populated, correctly placed tree. Kept because the blanket "needs per-line layout facts" reason genuinely does not apply to it and a 2.4.3/3.3.5 client of this library would need it; what was learned is that an addon shipping several library copies has to be read through its own TOC chain before any call site in it is evidence. **`SetColorTexture` has since been built too**, on the same footing: it is the modern spelling of `SetTexture`'s colour arm, which 1.12 already has (`0x770360`), so it composes in four lines of the same Lua chunk and adds no behaviour. Traced by porting the `Addon_Ports` pair — `Cinematic/Options.lua:701` paints its list border with it and died at session start without it, and OpenMapClassic its map chrome. Also in this family, each plausible and untraced this pass: `IsMouseOver`/`GetMouseFoci`/`IsDragging`/`SetResizeBounds`/`RegisterUnitEvent` (now traced: `Cinematic/Frames.lua:2611` is the next load blocker)/desaturation/rotation/the EditBox cursor-and-highlight getters. **`SetEnabled` has since been built**, on that same footing and for the same kind of reason: retail replaced 1.12's `Enable`/`Disable` pair (`0x780160`, `0x7801b0`) with the one setter, and a later-era addon writes the setter **unguarded on its own controls** even where it guards on someone else's — `Cinematic/Options.lua:4176` is a tick's own `Refresh`, greying it when a rule owns the row, and `:305` right above it is the same file guarding `control.SetEnabled and …` on a control it did not make. The raise unwound `RefreshOptions` → `SettingsChanged` → `SetProfile` → `Welcome.lua:43`, so **picking a profile from the welcome window applied the profile and then abandoned the panel refresh**, with the traceback in chat; that is what grom saw on 2026-11-02. Composed from the stock pair on Button's table, which CheckButton and LootButton inherit. EditBox takes it too, written out rather than composed because the reference gives a box no enabled state at all: it writes the mouse and keyboard the frame already owns and drops focus, so input is refused and the text is **not** greyed, which 1.12 has no slot for. A **Slider still answers neither this nor the trio** — addons duck-type on them to tell a control from a bar, which `tests/slider.rs` pins. All 12 new methods are registered in `widget_surface.rs`'s `ALLOWED_BEYOND` with their reasons |
| Container (`C_Container`) | done | `compat/classic_api/container.rs`; almost entirely translation over the stock 1.12 bag verbs' own data (`Model.containers`), not new game logic. `GetContainerItemID/Info`, `HasContainerItem`, `GetContainerItemDurability`, `GetContainerNumFreeSlots`/`GetContainerFreeSlots`, `CalculateTotalNumberOfFreeBagSlots`, `PlayerHasHearthstone`/`UseHearthstone` (scans bags 0-4 for item id 6948), `SwapItems`/`MoveItem`/`AutoStoreItem` (queue the same `ContainerMove`/`BagAutoStore` the stock pickup/place path does), `SortBags`/`SortBankBags` (no-ops — 1.12 has no sort algorithm to run) and the three sort-preference toggle pairs (stored, nothing downstream reads them) are real. Deliberately nil/false, not guessed: `GetContainerItemCharges` (same charge-slot-identity blocker as SuperWoW's), `GetContainerItemRepairCost` (server-only in vanilla), `GetContainerItemQuestInfo`/`GetContainerItemEquipmentSetInfo` (no such tracking exists, and no such feature exists in 1.12 at all for the latter), `IsContainerItemOpenable` (no lockbox flag tracked) |
| CreatureInfo (`C_CreatureInfo`) | partial | `compat/classic_api/creature_info.rs`, the 3 of 9 anything installed actually calls. `GetRaceInfo` and `GetFactionInfo` read a **new app→VM feed of the player's own `ChrRaces.dbc`** (`benilla-formats`' `chr_races.rs` → `benilla-app`'s `chr_races.rs` → `UiScript::set_race_info`), built because this crate holds no DBC and a frozen race table gets a modified realm's names wrong: **OctoWoW's row 10 displays "High Elf" where Blizzard's says "Blood Elf"**, while both keep `clientFileString "BloodElf"` for the art paths — the two columns genuinely disagree, so neither can be derived from the other, and a test pins that. The side on `GetFactionInfo` comes from `ui_unit.rs`'s `race_faction_group`, the same answer `UnitFactionGroup("player")` gives, so the two cannot disagree about a race; a non-playable row carries no side and reads nil rather than a guess. **`GetRaceInfo` answering nil past the last race is load-bearing** — pfUI walks `i = 1, 2, 3…` until nil, so an always-non-nil answer hangs the client at load; its own test says so. `GetCreatureID` decodes the template entry out of bits 24-47 of the 16-hex-digit GUID token the rest of `compat/` passes around, accepting **only** the creature high word so a player or pet GUID answers nil instead of a plausible-looking wrong number (the decode is inlined rather than calling `benilla_protocol::guid::entry` — this crate depends on no protocol or engine crate, and one shift is not worth breaking that boundary for). Not built: `GetCreatureInfoByID`, `RequestLoadCreatureByID`, `GetCreatureFamilyInfo`/`IDs`, `GetCreatureTypeInfo`/`IDs` (each needs a creature/family/type table this VM is not fed, and nothing installed asks) and `GetClassInfo` (the class table exists app-side as `ChrClasses` but has no VM feed yet — the same shape of work this row's race feed just did, if an addon ever wants it). With no install the race table stays empty and every reader answers nil, so an addon's race walk finds none and still loads |
| Item (`C_Item`) | partial | `compat/classic_api/item.rs`, 37 entries. Modern id-first and `ItemLocation`-keyed readers over the same state the stock item verbs read: `Model::item_templates` (the one `ItemTemplateView` cache every item tooltip renders through — a miss records the same `CMSG_ITEM_QUERY` ask the stock `GetItemInfo` does, so a modern caller warms the one shared cache, not a parallel one), `Model::containers` and `Model::inventory_slots`. **`ItemLocation` is accepted as the plain table addons build** (`{bagID=, slotIndex=}` / `{equipmentSlotIndex=}`): modern WoW's mixin is pure Lua sugar over exactly those two fields and every entry point only reads them, so the table *is* the contract; the mixin constructors themselves belong with `Mixin`/`CreateFromMixins` in the `Lua` namespace and are not faked here. Built: the existence/identity trio, `GetItemData`/`GetItemDataByID` (the upstream's kitchen-sink table, including the `isConjured`/`isOpenable`/`isLootable`/`isWrapper` flag bools off the template's raw `flags`), `GetItemInfoInstant`, the by-id and by-location getter pairs (name, quality, max stack, sell price, set id, inventory type, icon), `GetItemLink`, `GetStackCount`, `GetItemCount` (bags + worn, with the `includeBank` and charge-multiplying `includeUses` flags), `GetItemSpell` (the on-use trigger only — triggers 0/5, not an equip or chance-on-hit effect), `IsUsableItem`/`IsConsumableItem`/`IsEquippableItem`/`IsEquippedItem`/`IsItemOpenable`/`IsBound`, the `IsItemDataCached` pair (which deliberately record **no** ask — polling is not asking), the two inventory-slot name getters, and `UseItemByName`/`EquipItemByName` over the stock container-use queue. Not built, each with the reason in that file's header: the **guid** family (`GetItemGUID`, `GetItemLocation`, `IsItemGUIDInInventory`, …) — nothing in the model keys items by instance guid, and the modern `"Item-Server-…"` string has no source here; the **item-level** family (`GetCurrentItemLevel`, `GetDetailedItemLevelInfo`, `GetAverageItemLevel`) — item level is not in `SMSG_ITEM_QUERY_SINGLE_RESPONSE` and 1.12 exposes no such concept to the client; `GetItemStats`/`GetItemStatDelta` — the modern shape is keyed by `ITEM_MOD_*` *string* names resolved app-side, and returning the raw numeric keys under the modern name would silently mismatch; `GetItemUniqueness` (wants a limit-category pair 1.12 has no counterpart for); the `LockItem`/`UnlockItem` family (`ContainerSlot::locked` is a pending-operation flag the app owns, not a lock Lua may set); and `UseAtCursor`/`UseAtUnit`/`PickupItem`/`RequestLoadItemData*` (each needs an app-drained queue that does not exist yet) |
| AddOns (`C_AddOns`) | done | `compat/classic_api/addons.rs`, 10 entries, and deliberately **pure delegation**: every one calls the stock global (`script/addon.rs`) rather than reading `Model::addons` a second time, so the index-or-name parsing, the unknown-name placeholder answers and the load-gate verdicts keep one owner — a caller cannot get a different answer from `C_AddOns.IsAddOnLoaded` than from `IsAddOnLoaded`. `GetAddOnName`/`Title`/`Notes` and `IsAddOnLoadable` are `GetAddOnInfo` returns 1/2/3/5; `IsAddOnLoaded`/`LoadAddOn` pass straight through; `DoesAddOnExist` reads the `"MISSING"` reason rather than "something came back"; `GetAddOnSecurity` maps the stock `SECURE`/`INSECURE` string onto the upstream's `Enum.AddOnSecurityStatus`, answering `NotAvailable` (3) for an absent addon rather than defaulting to insecure (`Banned` (2) is unreachable — it comes from a server addon-banlist this client does not model). `GetAddOnOptionalDependencies` answers **none**, not the required list: 1.12's `.toc` has no optional-dependency directive at all, and returning the required ones would make a caller treat a hard dependency as skippable. `GetAddOnLocalTable` is not built — modern WoW passes each addon file a private table as a load argument and 1.12 passes addon files no arguments, so there is no such table to hand back; inventing an empty one would read as "my locals are empty" rather than "this client has no such feature". A fixture note worth keeping: the addon *index* array stays empty until the server's `SMSG_ADDON_INFO` reply lands, so any by-index read raises before it — faithful to 1.12, and what a test must call `note_addon_info_reply` to exercise |
| GameTooltip (reader methods) | partial | `compat/classic_api/tooltip.rs`, 8 widget **methods** (not globals) on the GameTooltip class table, same linking mechanism `frame.rs` documents. The valuable half of the namespace: addons constantly ask "what is this tooltip showing?" before annotating it. This needed **new state** — `TooltipState::subject` (`widget/kinds/mod.rs`, with a `TooltipSubject` item/spell enum): 1.12 keeps the same facts (the reference holds the item id at `tooltip+0x398`) but exposes no getter, so nothing in this client read them. Recorded at the **two renderers every verb funnels through** — `tooltip_item/render.rs`'s `render_view` (12 call sites, each now passing its own `item_id`, so the compiler enforced coverage) and `tooltip_spell.rs`'s `render_spell` — which is why `SetBagItem`, `SetMerchantItem`, `SetLootItem`, `SetHyperlink` and the rest all answer `GetItem` without each needing its own wiring; cleared with the content, so a `ClearLines` drops it. Built: `GetItem` (name, link, itemID), `GetSpell` (name, rank, spellID), `HasItem`, `HasSpell`, `GetUnit` (over the `unit_token` the stock `SetUnit` already kept), `HasUnit`, `GetOwner` (returns the real frame object through the same `frame_wrapper` `GetParent` uses), `IsEquippedItem`. Each returns *no values* rather than nils when there is no subject, the upstream's documented shape and what `if name then` branches on. Not built, each with the reason: `GetUnitGUID` — the modern getter promises the guid as of when the tooltip was set, and resolving the stored *token* now would be right most of the time and silently wrong exactly when it matters (a `"mouseover"` tooltip outliving its mouseover); `GetGameObject`/`HasGameObject` — no GameObject subject is recorded anywhere and there is no object-template cache keyed like `item_templates`; the rest of the `Set*ByID` aliases (`SetItemByID`, `AddSpellByID`, `SetInventoryItemByID`) — the stock verbs they alias already exist under 1.12 names, each needs its own argument-shape check against them, and no installed addon has asked for one; `SetTalentByID`/`SetEquipmentSet`/`SetTotem` — no backing (`Talent.dbc` unreachable from this crate, no equipment-set feature in 1.12 at all, no totem state). Since built: `SetHyperlinkCompareItem`, which this list had turned down on the grounds that the compare chain needs a shopping-tooltip pair — wrong, because 1.12's own merchant and auction compares drive that pair already (its own row below); and `SetSpellByID`, where the deferred shape check found there was no aliasing to do at all — `tooltip_spell::set_spell_by_id` is the shared body every 1.12 spell verb already funnels through and it takes a bare id, so the verb is the existing body reached by the argument it wants. `showRank` is the action's, not the spellbook's, because a caller naming a spell by id has no `subSpellName` label to read the rank off. 7 raises and 7 empty action-button tooltips in one session of grom's: SuperCleveRoidMacros tooltips a macro's resolved spell through it (`Core.lua:4217`), off pfUI's `ButtonEnter` |
| Quest (`C_QuestLog`) | partial | `compat/classic_api/quest_log.rs`, questID-keyed over the same log rows the stock verbs index by position — the gap being that 1.12's API never hands Lua a questID at all, so an addon can otherwise only key by an index that shifts when the log changes. Built: `GetInfo`, `GetQuestLogTitle` (the documented positional list, whose third value is `suggestedGroup` where the stock global keeps the tag — both coexist), `GetQuestIDForLogIndex` (0 for a header, nil out of range), `GetLogIndexForQuestID`, `GetHeaderIndexForQuest`, `IsOnQuest` (counts rows folded under a collapsed header, via `hidden_quest_ids`), `IsUnitOnQuest` (answers for `"player"`; false for any other token, since another unit's quest list is not tracked — the same blocker the stock `IsUnitOnQuest` already has), `GetNumQuestObjectives`. Not built: `RequestLoadQuestByID`/`IsQuestDataCachedByID`/`GetTitleForQuestID`/`GetQuestDetails` — all four probe a *standalone* questID-keyed static-info cache fed by `CMSG_QUEST_QUERY`, which benilla has none of (`QuestLogEntryView::detail` is per-log-row, so nothing is knowable about a quest not in the log, and `QUEST_DATA_LOAD_RESULT` has no sender); a cache plus its query is app-side plumbing. The bare `GetQuestLogLeaderBoardID` is also not built: `QuestLogObjectiveView` carries `kind`/`text`/`cur`/`req` but no creature/object/item id, so there is nothing to return — closing it means carrying that id along from the app's template read |
| Faction (`C_Reputation` + 3 bare globals) | partial | `compat/classic_api/faction.rs`. Bare: `GetFactionIDByIndex`, `GetFactionInfoByID` (the same eleven values `GetFactionInfo` returns, keyed by id), `GetFactionParentID`. `C_Reputation`: `GetFactionStandings`, `GetFactionDataByID`/`ByIndex`, `GetWatchedFactionData`, `SetSelectedFactionByID`, `SetWatchedFactionByID`, `ToggleFactionAtWarByID`, `IsFactionActive`/`ByID`, `SetFactionInactiveByID`/`SetFactionActiveByID`. Every setter queues onto the **same** `reputation_sends` queue the stock pane's own toggles use, so an id-keyed call and an index-keyed one are indistinguishable downstream and cannot race; a faction not in the list sends nothing rather than a wrong slot. **One scope limit, stated once in that file's header:** upstream answers for any `Faction.dbc` row including unencountered factions (DBC name + Neutral defaults), and `benilla-ui` holds no DBC, so these answer for a **listed** faction and nil otherwise — narrower reach, identical shape for anything a caller reaches by walking `GetNumFactions()`. Not built: `GetLastStandingChange` — `ReputationState` is a whole-list snapshot with no delta or history to answer from |
| FriendList (`C_FriendList`) | partial | `compat/classic_api/friend_list.rs`, named tables over `Model.social`: `GetNumFriends`, `GetNumOnlineFriends`, `GetFriendInfoByIndex`, `GetFriendInfo` (by name, case-insensitive), `IsIgnored`, `SendWhoQueryByName` (queues the stock `SocialRequest::Who`, so modern and stock `/who` share one request path), `GetNumWhoResults` (both counts), `GetWhoInfo`. Not built: `SetFriendNotes`/`ByIndex` — friend notes are a 2.x feature and `SMSG_FRIEND_LIST` carries no note field, so accepting one would make a notes UI look like it worked; `IsFriend`/`IsIgnoredByGuid` — both key on a GUID and the social lists hold names only (the app resolves guid→name before pushing, keeping no reverse map), while the name-keyed `IsIgnored` sibling is built. `IsWhoQueryPending` answers false always: the app drains the request and pushes the reply as a whole new state, keeping no in-flight marker |
| Gossip (`C_GossipInfo`) | done | `compat/classic_api/gossip.rs`, all 11. Table-per-row where 1.12 returns flat positional runs (`GetGossipOptions` strides by 2). Selection stays **index-keyed**, documented in-file: `gossipOptionID` on a modern client is a server id 1.12 never sends, so `SelectOption`/`SelectOptionByIndex` both take the 1-based position and both queue onto the stock `gossip_selects`; `SelectAvailableQuest`/`SelectActiveQuest` take a per-side position and map it to the whole-list position, the same mapping the stock verbs make. A coded option queues nothing, as the stock binding skips it. Empty tables never nil, so `getn` is always safe |
| MerchantFrame (`C_MerchantFrame`) + Mail link getters | partial | `compat/classic_api/merchant_frame.rs`. Real: `GetItemInfo` (named table over the merchant row), `GetBuybackItemID` (the stock buyback verbs answer name/texture/price but never the id — the whole gap), `GetNumJunkItems` (grey stacks in bags 0-4, real because `ContainerSlot` tracks quality). Honest constants rather than stubs: `IsMerchantItemRefundable` → false (refunds are 4.x; 1.12 has buyback instead, already exposed), `IsSellAllJunkEnabled` → false and `SellAllJunkItems` a no-op (later-era vendor feature, so a UI gating a button on it correctly hides it rather than selling nothing while the caller believes otherwise). **Also closes two SuperWoW rows:** `GetSendMailItemLink` (real per-instance link off the attached cursor item) and `GetInboxItemLink` (the *basic* itemID-only form, which is what upstream specifies here deliberately — built from the row's `item_id`+`item_name`, since the app pushes links for bag/bank/cursor items but not inbox ones). Both take the optional `attachmentIndex` and answer nothing for anything but nil/1, as 1.12 mail holds one attachment |
| CVar (`C_CVar`) | done | `compat/classic_api/cvar.rs`, all 8, over the same registry the stock `GetCVar`/`SetCVar`/`RegisterCVar` drive (`script/cvars.rs`). `GetCVarInfo`'s seven returns; `DoesCVarExist` (true exactly when `GetCVar`/`SetCVar` work, which is upstream's own stated invariant and a test pins it); `AreCVarsLoaded` (always true, as upstream documents and for its reason — settings load before any Lua exists); `GetCVarBool` on upstream's documented coercion table (`"true"` case-insensitive, any non-zero numeric, everything else false, nil for no row so false and absent stay apart); `GetCVarBitfield`/`SetCVarBitfield` as real 1..=64 bit arithmetic routed back through the stock `write_cvar`, so a bit write queues to the host and dirties the config exactly as a `SetCVar` would. `isReadOnly` answers `false`, and that is honest rather than a stub: `write_cvar` refuses only a name with *no row*, never a registered one, so `SetCVar` really does work on every CVar this reports on — a fork that later makes some row refuse writes should flip this to read that. `SetTempCVar`/`RemoveTempCVar` are **fully correct, not just Lua-observable**: a new `CvarSlot::temp_original` remembers the pre-temp value and `UiScript::cvars_snapshot` reports *that* to the saver, so a temp override is live for `GetCVar` yet never written to `config.toml` — which is the whole contract of a temp CVar. Not a 1.12 concept at all (the reference has no temp CVar) |
| NamePlate (`C_NamePlate`) | done | `compat/classic_api/nameplate.rs`, all 4, over the plate pool benilla already drives (`script/nameplate.rs`'s `NamePlates`, fed by `vplates.rs`). The GUID↔frame mapping existed already for SuperWoW's `frame:GetName(1)` (`guid_for_frame`); this adds its two inverses, `NamePlates::live` and `frame_for_guid`. `GetNamePlates`/`GetNamePlateGUIDs` answer in pool order and pair by index (a test walks both lists and matches each frame to its own GUID); `GetNamePlateForUnit` resolves through `Model::unit`, so SuperWoW's extended token grammar (raw GUID, `markN`, `<token>owner`) works as a unit argument here too; `GetNamePlateForGUID` takes the same 16-hex-digit token the rest of `compat/` passes around. One stated deviation: modern WoW hands back a *container* whose `.UnitFrame` child is the plate, because its nameplates are FrameXML-driven — benilla's are engine frames with no wrapper, so these return the plate itself and an addon reaching for `.UnitFrame` finds nil rather than a fake child. `GetNamePlates`' `includeForbidden` argument is accepted and ignored: 1.12 has no protected-frame split to filter on |
| Macro (`C_Macro`) | partial | `compat/classic_api/macro_ext.rs`: `GetMacroIcon`, `CreateMacro`, `EditMacro`, over the same table the stock macro globals drive (`script/macros.rs`). Upstream's stated reason for the namespace only half-applies here — its complaint is that stock's icon argument is an *index* into a list holding no `INV_*` item icons, but benilla's own `icon_path` already took a string or an index, so a string icon was never refused. What these genuinely add is the signature: `CreateMacro`'s fourth argument is `isCharacterMacro` where the stock global's fourth is `localOnly` and per-character is its *fifth*, and `EditMacro` accepts a macro **name** in place of an index. `GetMacroIcon` re-adds the `Interface\Icons\` prefix on read, with the one deviation stated: upstream answers the icon a macro *shows* (the resolved spell's or item's when a `#showtooltip` resolved over a question-mark icon), where this is always the macro's own stored icon — upstream's own documented fallback. Not built, each for a reason in that file's header: `GetMacroSpell`/`GetMacroItem` (both answer for a resolved `#showtooltip`, backed upstream by a spellID cache the editor fills at save time; benilla parses no directive, keeps no such cache, and resolving a body's first `/cast` to `(name, rank, spellID)` needs the rank-aware spellbook lookup `C_Spell`'s row already notes is unbuilt), `StopMacro` (stops the body *running now*, and benilla executes no macro bodies at all — no `RunMacro`, no depth counter, nothing to stop), `C_Macro.SetMacroDisplay` (no per-macro action-button display override is tracked), and the four `Get*MacroIcons` enumerations (they split `loose` on-disk icons against `mpq` archive ones; `Model::macro_icons` is one flat `Vec<String>` with **no provenance**, so that axis cannot be answered at all, and splitting on basename alone would silently under-report whichever source the host did not push) |
| Action (`GetActionInfo`) | done | `compat/classic_api/action.rs`, one bare global, over the same action table the stock `GetActionTexture`/`GetActionCount`/`IsConsumableAction` read (`script/action.rs`'s `Model::actions`). Upstream unpacks a `uint32` type tag and then has to disambiguate its one ambiguous tag (macro-or-bag-item) by walking the macro-slot map; benilla needs none of that, because the host pushes `ActionSlot::kind` already separated into the three `ACTION_KIND_*` bytes — the tag is read, not inferred, and that ambiguity does not exist here. One place this is *better* than upstream: upstream returns `"item", nil` for a bag-instance reference because extracting the id "needs more reversing than we've done", where benilla's slot carries the resolved id for every kind. `subType` is `"spell"` only for a spell action, as upstream documents |
| `GameTooltip:GetUnitGUID` | **done — a deliberate reversal, with a new mechanism** | `compat/classic_api/tooltip.rs`, the 9th reader method. The `GameTooltip (reader methods)` row above lists this as *not built*, and the objection recorded there was and is correct: a unit *token* is resolved against the live snapshots per call, so re-resolving `TooltipState::unit_token` at read time answers for whatever that token names **now** — right most of the time and silently wrong exactly when it matters, because a `"mouseover"` tooltip routinely outlives its mouseover. What changed is not the standard but the mechanism: the guid is now **recorded beside the token at `SetUnit` time** (new `TooltipState::unit_guid`, `widget/kinds/mod.rs`; written by `tooltip_unit.rs`'s `set_live_token`, cleared by `tooltip/mod.rs`'s `clear_content` with the rest of the content). The getter therefore hands back a set-time fact and resolves nothing, which *is* the modern getter's promise — and the stale-token case it used to be wrong about is now the case it is most right about. Shape pinned by the live call site, not by memory: pfUI's `modules/tooltip.lua:81` is `local _, guid = GameTooltip:GetUnitGUID()` feeding `UnitTokenFromGUID`, so it returns `(name, guid)` — `GetUnit()`'s two-value shape with the guid in the token's place, and **no third value**, since nothing pins a third position. The *name* is resolved from the guid (through `Model::unit`'s SuperWoW raw-guid arm), not from the token, so the pair always describes one unit; a guid nothing can reach any more answers the guid with no name, because the identity outlives the snapshot. Nothing at all when `SetUnit` saw guid 0, which leaves `HasUnit()` true and is what pfUI's own `guid and UnitTokenFromGUID(guid)` reads. Built because the absence cost **14 errors in one play session** — that call site is on the tooltip's `OnShow`, so it fires on every unit hover. The test fails against the rejected mechanism, not merely against absence: `get_unit_guid_keeps_answering_for_the_unit_set_unit_saw_after_the_token_moves_on` |
| `INVSLOT_FIRST_EQUIPPED` / `INVSLOT_LAST_EQUIPPED`, `GetInventoryItemDurability` | done | `compat/classic_api/item.rs`'s new `install_globals` — bare globals, which is how upstream's own list spells them (it writes `C_Macro.CreateMacro` in full and leaves these unqualified). The two constants are **1 and 19**, read off this tree rather than a later client's headers: `char_stats.rs`'s `InventorySlots` is documented "0 ammo, 1..=19 equipment, 20..=23 the equipped bags", its `SLOT_INFO` is `PaperDollItemFrame.dbc`'s own table with `HeadSlot` 1 and `TabardSlot` 19, and `item.rs`'s existing `inventory_slot_token` enumerates the same 19. Neither name is 1.12's (`reference/1.12-globals.tsv` has no `INVSLOT_*` row at all — 1.12 spells each slot as `GetInventorySlotInfo("HeadSlot")`), and their absence was a session's **first** error: pfUI uses them as `for` bounds at module scope four times (`modules/panel.lua:414`, `:445`, `modules/itemcount.lua:7`) and a nil bound raises "'for' initial value must be a number", taking the enclosing block with it. The rest of the `INVSLOT_*` family is deliberately left out: nothing installed asks, and 1.12 already answers each slot by name. `GetInventoryItemDurability(slot)` is the one member of the `GetInventoryItem*` family 1.12 lacks — the reference ships the `GetInventoryItemBroken` predicate and never the numbers behind it — and needed **no new feed**: `InvSlotView::durability` already carries `ITEM_FIELD_DURABILITY`/`ITEM_FIELD_MAXDURABILITY` (fed by `ui_char.rs`'s `slot_view`), which the item tooltip's "Durability X / Y" line and the doll's red tint already render. Slot-only, no unit argument, as the modern function and every pfUI call site have it. Three answers kept distinct: **no values** for an empty slot (what `if cur and max then` branches on), the live pair for a damageable item, and **`(0, 0)`** for a worn item with no durability at all — the feed stores that as `None`, so it is unfolded here, because a worn ring is not an empty finger |
| `GetSpellBonusDamage` | done | `script/char_stats.rs`, beside the `UnitDamage` that reads the same wire field. A school's spell power: 1.12 has no character-sheet line for it and no global to ask, which is why it reads as a later-client function — but **the number is already streamed**. A vanilla server folds item spell power into `PLAYER_FIELD_MOD_DAMAGE_DONE_POS`/`_NEG` (`_ApplyItemBonuses` → `ApplySpellDamageBonus`), the very field `UnitDamage` already reports index 0 of as the physical pos/neg pair, so schools `[1..7]` were arriving and being dropped at the feed: `ui_char.rs` read `player_mod_damage_done_pos(0)` alone. The snapshot now carries `damage_bonus_pos`/`_neg` as `[i32; 7]` (the shape `resistance_pos`/`_neg` already use) and `UnitDamage` takes `[0]` of it, so there is one model of the field rather than a scalar and a derived duplicate. **Why it mattered**: pfUI's player module polls schools 2..7 every 0.25s from its throttled `OnUpdate` to draw a "+N SP" readout (`modules/player.lua:92`), so on a caster the missing global raised *per tick* — 433 runtime errors in one logged session on a fresh warlock, the single largest error source in the log, and invisible on a warrior because the readout resolves to 0 and never shows. Schools are 1-based (1 physical … 7 arcane) and anything off that range raises `Usage: GetSpellBonusDamage(school)`, as the DLL does (nampower's `GetSpellPower` over the same field keeps answering 0). Its sibling `GetSpellBonusHealing` stays **unbuilt and is not approximable**: vanilla has no healing player field at all — 0x40A is `PLAYER_FIELD_BYTES`, the healing-done fields are a 2.0 addition — so there is nothing on the wire to read, and the number would have to be summed from equipped item stats. Nothing installed calls it. `UnitSpellHaste`, which the same pfUI function calls one line earlier, stays `todo` for the reason its own row gives (no haste stat exists in 1.12); it is reached only when that module's haste display is switched on, which this player's config has off |
| `GetAddOnEnableState` (the legacy global) | **deliberately not done — checked, not assumed** | Upstream's own `docs/API.md` AddOns section lists the ten entries above and **not** this one, and keeps 1.12's `GetAddOnInfo` with `enabled` 4th. So the DLL actually loaded on this install does not define it either: adding it here would be a *divergence from the player's own client*, not parity with it. It would also break the one addon that asked for it. `AI_VoiceOver/Compatibility.lua:121` gates **two** definitions on one `if not GetAddOnEnableState` — its own enable-state fallback *and* a modern-shaped `GetAddOnInfo` that drops the `enabled` return. Define the global and VoiceOver keeps 1.12's 8-tuple while reading it at modern offsets, so `VoiceOver.lua:84`'s `select(5, GetAddOnInfo("VoiceOver")) ~= "MISSING"` reads `loadable` where it means `reason`, is true for a folder that is not installed, and raises the "delete your old VoiceOver folder" popup every login — twice, `AI_VoiceOver_112` too. Recorded because this was first diagnosed the other way round: the three `AI_VoiceOverData_*` modules look unloaded in the log and are not. They load inside AI_VoiceOver's own `ADDON_LOADED`, 224 ms of it, before the walk ever reaches their rows — and the walk's `is LoadOnDemand — not loaded (no LoadAddOn() yet)` line used to be printed unconditionally, so it went on saying "not loaded" about addons already in memory. That line is now gated on `UiScript::addon_is_loaded` |
| `C_Item.GetItemInfo` | done, delegating | `compat/classic_api/item.rs`. Calls the **stock 1.12 global** (`script/item_stats.rs`), which owns the template cache and the `CMSG_ITEM_QUERY` warm an uncached id records — so a modern caller feeds the one shared cache and a hook over the stock global is honoured, same discipline as `C_AddOns`. The shape is modern WoW's, by exactly the transform `item_stats.rs`'s own comment already names ("later clients insert `itemLevel` at 4"): returns 1..3 pass through, **position 4 is nil**, stock's 4..9 land at 5..10. Nil rather than a number because item level is not in `SMSG_ITEM_QUERY_SINGLE_RESPONSE` and 1.12 exposes no such concept (the same reason `GetCurrentItemLevel` stays unbuilt) — a fabricated 0 would read as a level-0 item where nil reads as "not known here", which a caller can tell apart. Modern positions and not 1.12's because a live call site against the real DLL pins them: pfUI's `modules/bags.lua:457` reads `local _, _, q, _, _, _, itype` and tests `itype == "Quest"` at `:475`, and position 7 is the subType *string* in the modern run against the stack *count* in 1.12's — forwarding the nine verbatim would have left that test silently never firing. Same evidentiary standard as the `ColorMixin` row below. Stops at 10: modern's 11th onward (sellPrice, classID, subclassID, bindType, …) are facts this client holds, but nothing available pins their *order* and each already has its own `*ByID` entry, so they are left off rather than placed from memory |
| The `Get*ItemID` family (8 bare globals) | done | `GetQuestItemID`, `GetQuestLogItemID`, `GetLootSlotItemID`, `GetLootRollItemID`, `GetMerchantItemID`, `GetInboxItemID`, `GetTradeSkillItemID`, `GetTradeSkillReagentItemID` — each a reader beside that row's own `*Link` getter, in its own domain module (`quest.rs`, `quest_log.rs`, `loot.rs`, `loot_roll.rs`, `merchant.rs`, `compat/classic_api/merchant_frame.rs`, `tradeskill/api.rs`), over state already held. Not 1.12 names: 1.12 exposes a row's item only as a **link**, and only once the item's template has landed to give it a name and quality. **pfUI's vendor-price line is keyed on the id, never the link** — `modules/sellvalue.lua` hooks each `Set*Item` tooltip verb, takes the row's id and asks `C_Item.GetItemSellPriceByID`, so a missing getter answers nil and `AddVendorPrices` returns on its first line. That was grom's "no item values on quest-reward tooltips", and it was never about quests: the only two of these this client had were `C_Container.GetContainerItemID` and `GetInventoryItemID`, so bag and equipped items had a price line and quest rewards, loot rows, loot rolls, merchant rows, mail attachments and trade-skill rows did not. The id is also the **earlier** fact — it rides the packet where the link waits on the template — so these answer on the first hover, which the `*Link` getter beside each of them cannot (`quest::tests::the_quest_item_id_answers_before_the_link_can`). A trade-skill **enchant** answers nil, having no product item, the same corner `GetTradeSkillItemLink` covers with a `spell:` link |
| `IsSpellKnown` (bare) | done | `compat/classic_api/spell.rs`'s new `install_globals`, matching upstream's own heading "Spell (`C_Spell`, plus several bare globals)". It hands out **the same function value** `C_Spell.IsSpellKnown` holds, lifted out of that table rather than written twice — so the two spellings cannot drift and there is no second body to maintain (`the_bare_is_spell_known_is_the_very_function_c_spell_holds` asserts the identity, not just the behaviour). Not a 1.12 name: 1.12 asks "do I know this" only by walking the book with `GetSpellName(i, "spell")`, never by id. pfUI's `modules/bags.lua:703` calls it bare, 3 occurrences in one session |
| `GetMacroSpell` (bare) | done — **the "not built" note in `macro_ext.rs` was wrong about this client** | `compat/classic_api/macro_ext.rs`'s `install_globals`. The triage item that produced this said `C_Macro.GetMacroSpell` already existed and only needed exposing; it did not exist anywhere, and that file's header gave a reason — "resolving a body's first `/cast` line needs the rank-aware spellbook lookup `C_Spell`'s row notes is unbuilt". **Both halves do exist and are already load-bearing.** `benilla-app`'s `ui_macro/run.rs` is a traced reimplementation of the reference's own macro→spell derivation (`0x4efe00` writing `[rec+0x564]`, reading the `SLASH_CAST%d` aliases as Lua globals exactly as `0x703bf0` does, plus a `CastSpellByName(` arm) and resolves through `spellbook.rs`'s `resolve_spell_by_name`, the same resolver `CastSpellByName` and `/cast` use; the action bar has been reading its result for a macro slot's cooldown, usability and range all along. So this is **not new derivation** — it is the existing one, fed into the VM as `Model::macro_bound_spells` by the existing `rebind_macro_spells` system (no new system, no new file, no ceiling movement) and read back by id through the same `spell_display` `C_Spell.GetSpellName` uses. Returns `(name, rank)`, two values only: pfUI reads `effect, rank = GetMacroSpell(id)` (`libs/libpredict.lua:1027`) and compares the first to a spell name (`modules/swingtimer.lua:430`), so a bare-spellID return (what the newest clients give) would fail both, and no third value is appended because nothing pins its position. Rank is a string, `""` when rankless, the rule the stock `GetSpellName` already keeps. Only resolved spells cross the feed: `BoundSpell::None` and `BoundSpell::Unresolved` are both "no spell" to Lua, which has one way to say it, while the bar needs them apart. Stated latency: one frame after an in-Lua `EditMacro`, the identical delay the action bar already has, from the identical source. `GetMacroItem` stays unbuilt — the reference's macro record binds a spell and has no item counterpart to derive |
| `GetInventoryItemRepairCost` | todo, blocked | pfUI reaches it in the *hover* arm of the durability panel widget the two `INVSLOT_*` constants above unblocked (`modules/panel.lua:416`), guarded as `(GetInventoryItemRepairCost(id) or 0)` — which does not help, since a nil *global* raises before `or` runs. Deliberately not built, and not stubbed to 0: 1.12 computes repair cost **server-side only** and the client never receives or derives a per-item figure (the same blocker already recorded for `C_Container.GetContainerItemRepairCost`, `container.rs`'s header). `0` would read as "this item repairs free", which is a wrong answer a caller cannot detect, where a nil-call error names the function. The client-side repair numbers that *do* exist are the merchant window's own `CanMerchantRepair`/`GetRepairAllCost`, which are a different fact (the whole-inventory total at an open vendor) and cannot be divided back into per-slot costs |
| `C_Container.GetContainerItemCharges` (restated, measured) | todo, blocked — now the harness's first session error | No change made; recorded because fixing the `INVSLOT_*` `for` bound moved this to the front of the queue. `container.rs` installs it returning nil by the stated decision (`item_spell_charges` is a raw signed field and no item-template column says which of an item's five spell-trigger slots is a consumable charge rather than an equip/proc effect — the same blocker as SuperWoW's charges extension above). pfUI's `modules/bags.lua:452` then does `if charges > 1`, which raises "attempt to compare number with nil" and is now the harness's first session error for pfUI, two lines **above** the `C_Item.GetItemInfo` call this pass fixed. It did not appear in the live session log at all (bag stacks there were not 1, so the guarded block was skipped) — the harness's synthetic bag fixture is what reaches it. Unblocking it needs the item-template charge column, not a change here |
| `SetScript("OnInputLanguageChanged")` refusal | **examined and deliberately kept** | Not a DLL feature and not an addon's call at all: both occurrences in the live session (`errors…18-53-31.log`, world entry and `/reload`) are **stock FrameXML** — `ChatFrameEditBox` in `FloatingChatFrame.xml`, off `ChatFrame.xml:121`'s script slot. `object/events_regions.rs`'s `set_script` raises for real 1.12 script kinds nothing fires, by a stated decision ("an accepted handler that never runs fails silently"), and `OnInputLanguageChanged` is named in that comment. Accept-and-ignore was weighed and rejected: the reference accepts it because the reference has an IME to fire it, benilla has none, and silently installing a handler that can never run is the exact failure that comment exists to prevent. It is already recorded as a **warning**, not an error, and two tests pin it by name — `world_entry_tests.rs`'s `a_clean_world_entry_raises_only_the_warnings_we_have_named` (where it is one of exactly two named deviations) and `script/tests/input.rs`'s `the_unfired_script_kinds_still_raise_rather_than_silently_accepting`. The name leaves that list when something fires it, not to quiet a log line |
| ~60 namespaces, remaining ~515 functions, 50+ events | todo | full per-namespace function list fetched from the upstream repo's own `docs/API.md`: `docs/classic-api-functions.md` at this repo's root — re-fetch upstream before resuming, that file is a point-in-time names-only snapshot. One file per namespace under `compat/classic_api/` (`container.rs` done; `spell.rs`/`spellbook.rs`/`unit_auras.rs`/`state.rs` may be in progress or done by the time this is read — check their own status before re-doing them) |
| `ItemLocation`, `ItemLocationMixin` | done | `compat/classic_api/item_location.rs`, a Lua chunk over the existing `CreateFromMixins`. **The single largest error source measured in a real session: 12,570 lines**, one `attempt to index global 'ItemLocation'` per bag slot per `OnUpdate` pass of pfQuest's quest-item watcher (`database.lua:207` walks five bags, `:216` all 19 equipment slots). `item.rs` was already designed for this — its header states that the mixin is pure sugar over `{bagID, slotIndex}` / `{equipmentSlotIndex}`, that the plain table *is* the contract, and that the constructors "belong with `Mixin`/`CreateFromMixins`"; this is that deferred half, so nothing in `item.rs` changed and a hand-built table still works. Every member has backing and all are built: the two setters, `Clear`, `IsBagAndSlot`/`IsEquipmentSlot`/`HasAnyLocation`, `GetBagAndSlot`/`GetEquipmentSlot`, `IsEqualTo`, and `IsValid` — which is literally `C_Item.DoesItemExist(self)`, so it cannot disagree with the `GetItemName` on the next line. Three shapes are load-bearing and pinned: the constructors are defined with `:` (every installed call site writes `ItemLocation:CreateFromBagAndSlot(...)`, and so does Blizzard's own `ItemLocation.lua`); `IsBagAndSlot` compares against **nil**, not truthiness, because the backpack is bag `0` and pfQuest's loop is `for bag = 4, 0, -1`; and the setters clear the other kind's fields, because `item_loc` tests `equipmentSlotIndex` first and a half-cleared object would resolve to the wrong slot. Not built: `IsEqualToBagAndSlot`/`IsEqualToEquipmentSlot` (nothing calls them, and `IsEqualTo` plus a constructor is the same answer) |
| `C_CreatureInfo.GetClassInfo` + a new `ChrClasses.dbc` feed | done | `compat/classic_api/creature_info.rs`, closing the gap that row's own "Not built" list named. **Costliest absence in the surface by blast radius rather than by count**: pfQuest calls it at *file scope* inside `for id = 1, 32` (`database.lua:408`, building `pfDB.bitclasses`), so the nil call aborted `database.lua` there and **every `pfDatabase` function defined below line 408 was never defined at all** — the session log's separate `GetBitByRace` (`:609`), `AddCustomIcon` (`:1897`) and `GetQuestIDs` (`:1928`) failures were all this one abort, not three gaps, and the addon harness ranked it as one of only two first-load errors in the whole corpus. Built as a feed, not a table: `benilla-formats`' `chr_classes.rs` gains its name block's enUS column (field 5) and the class file token (field 14) beside the three columns it already read, `model.rs` gains `ClassInfo`/`class_info`, `script/class_info.rs` the 19-line `set_class_info`, and `benilla-app`'s new **`ui_chr_classes.rs`** the `PostStartup` push — the `ui_*` name because `ui_script_wall.rs` only lets that family name `UiScript`, and a second file because `chr_classes.rs` loads the same table for three engine readers and must not learn the VM exists. Read rather than carried for `ChrRaces`' reason: a patched realm owns the display name, and `classFile` is an independent column — a test pins both against the shipped DBC and confirms fields 5 and 14 by their nine-rows-with-gaps-at-6-and-10 shape. **Stated rather than glossed**: on this shipped enUS table the two columns *coincide*, `name:upper() == classFile` for all nine rows, and a test asserts that too — so a feed that derived the token from the name would pass every real-data assertion and go wrong only on a renamed or localized realm. That is why the app-side test uses a deliberately renamed row (the class-side shape of `ChrRaces` row 10's "High Elf"/"BloodElf"): without it the property is untested, which the discrimination pass caught. **Nil for a gap is load-bearing**, differently from `GetRaceInfo`'s nil: ids 6 and 10 carry no row in 1.12, pfQuest walks straight through them, and borrowing a neighbour would key `bitclasses[2^5]` to the wrong class rather than leave it empty. No `Update` system, so no `UPDATE_ACTIONABLE_CEILING` change |
| `TableUtil` | done | `compat/classic_api/lua/tables.lua`, the whole namespace beside the bare table helpers. **Not a ClassicAPI function and not 1.12's**, but this install's pfQuest calls `TableUtil.Execute` at **file scope** (`map.lua:21`, renaming its minimap pins for Gatherer-compat); with it nil `map.lua` aborted and `pfMap` was never defined. `Execute` walks `pairs`, not `ipairs`, and the callback takes the **value only**, never the key; tests pin both |
| `table.wipe` | done | `compat/classic_api/lua_ext.rs`, **aliased** to the bare `wipe` `script/stdlib.rs` already defines — literally the same function value, so the two names cannot drift. That matters because `wipe`'s body is not a `pairs` clear: it walks `tremove` down from `getn` to reset Lua 5.0's *remembered table size*, which a second copy would get wrong and a refilled list would then read holes out of. pfUI's nameplate module calls `table.wipe(plate.cache)` on every plate refresh (`modules/nameplates.lua:1023`) and with only the bare name it raised **2,859 times in one session**, stopping the plate styling mid-refresh — the module was running (the `NAME_PLATE_*` events had just started firing), it simply could not finish. A test asserts identity (`table.wipe == wipe`), not merely presence, and was verified to fail without the alias |
| `UnitCreatureTypeID` | done | `compat/classic_api/unit_extra.rs`, over new `UnitState::creature_type_id` — `SMSG_CREATURE_QUERY_RESPONSE`'s `CreatureType`, which `ui_unit.rs` was already receiving and discarding after converting it to the localized word. Both are carried now: the word is what 1.12's `UnitCreatureType` answers, the number is what this answers, and deriving either from the other would mean a reverse lookup through a localized string — wrong on any non-enUS realm. **The argument is a GUID, not a token**, in its only caller (`pfUI/modules/nameplates.lua:295`), which resolves through the SuperWoW raw-GUID arm so neither form needs a special case. This supersedes the earlier `todo` that listed it as needing data the client lacked; the number was always there. **Why it mattered visually**: the call sits in `TotemPlate` → `CreatureType`, reached from the plate refresh at `:1111` — *above* the whole block that `SetPoint`s and `Show`s `plate.name`/`level`/`health`/`glow`/`guild`. So every refresh aborted before laying its own art out, and the user saw plates that were styled-but-misaligned with wrong colours rather than unstyled. Its own comment is `-- nil retries next call`, so it re-raised per plate per frame: 1,014 times in one session |
| `table.unpack` | n/a — not reached | 5.0's table library has eight members and this is not one, so it is genuinely absent. Left that way: its only call sites are in `pfQuest/toolbox/extractor.lua`, a data-extraction dev tool **not listed in pfQuest's `.toc`**, which never loads in play. Recorded so the next sweep does not re-flag it |
| `PlayerUtil.GetClassFile` | done | `compat/classic_api/player_util.rs`. The **second** of two walls in pfQuest's `database.lua`, found by re-running the harness after the `GetClassInfo` row above cleared the first: the abort moved 478 lines down, from `:408` to `:886`'s module-scope `local isdruid = PlayerUtil.GetClassFile() == "DRUID"`. Both are needed for the measured cascade — with only the first fixed, `GetBitByRace` (`:609`) exists but `AddCustomIcon` (`:1897`) and `GetQuestIDs` (`:1928`) still do not, and `icons.lua` still dies on the first of those. Not a ClassicAPI function either (`PlayerUtil` is Blizzard's own FrameXML helper, absent from `docs/classic-api-functions.md`). **Unlike `TableUtil.Execute`, the body here is not upstream's verbatim** — every path to `PlayerUtil.lua` 404s and `warcraft.wiki.gg`'s FrameXML index lists the name with no signature — so it is built on a *forced* reading rather than a fetched one: the namespace means the player so it takes no argument, "class file" is the engine's own word for the locale-independent token, and this client already answers that exact fact as `UnitClass("player")`'s second return. It reads the same `PlayerRecord::class` pair that binding reads, so the two cannot drift, and a test asserts they agree. nil before the record lands, which is both what `UnitClass` answers then and what the `== "DRUID"` call site needs. The other eleven members are unbuilt: four spec getters plus `CanUseClassTalents` describe a specialization system 1.12 has none of, and the rest would be second spellings of `UnitClass`/`RAID_CLASS_COLORS`/`C_CreatureInfo.GetClassInfo` |
| Map (`C_Map`) | partial | `compat/classic_api/map.rs`, the 3 of upstream's 27 that read data already in this VM, over the world-map catalog `ui_world_map.rs` pushes once at world entry — **no new feed and no second DBC read**, so these cannot disagree with what the map window itself draws. This supersedes the `C_Map.GetMapOverlays` entry in the "ClassicAPI tail" row above. The error count (19) badly understates this one: pfQuest's modified copy has **deleted** its shipped zone-size, subzone-placement and area-trigger tables in favour of these calls (`db/minimap.lua`, `db/zones.lua`, `db/areatrigger.lua` are now stubs saying so), and almost every call site is guarded with `if C_Map and C_Map.X then`, so an absent namespace degraded *silently* into a pfQuest with no zone sizes and no subzone index. Only pfUI's is unguarded (`modules/mapreveal.lua:119`), and that is where the 19 came from. Built: `GetMapWorldSize(areaID)` → the `WorldMapArea` loc rect's two spans in yards, `left - right` across and `top - bottom` down, the same pair `worldmap.rs`'s own `area_grid_cell` un-lerps hovers through and the order pfQuest divides by (`map.lua:1367`); it answers **no values** for a degenerate rect rather than a truthful `0`, because the caller's next line is `mapZoom / mapWidth` and an infinite scale stacks every pin in one place. `GetMapAreaIDs()` → `{ [mapFolder] = areaID }`, the first reader of a `WorldMapZoneView::area_id` column nothing had ever read, keyed by `GetMapInfo()`'s own string because a city or instance map has no zone-dropdown index to look itself up by. `GetMapOverlays([areaID])` → **every** `WorldMapOverlay` row of the zone, explored or not, which is the one thing separating it from the stock `GetNumMapOverlays`/`GetMapOverlayInfo` pair (those are the *revealed* list, gated on `PLAYER_EXPLORED_ZONES_1`) — pfUI diffs the two to find what is still fogged, and a test asserts they disagree on an unexplored zone. That needed two new `WorldMapOverlayView` fields: `texture_name` (the bare DBC leaf, carried rather than split back out of the path so `textureName` and `texturePath` are the same string by construction) and `area_id` (slot 0, the sub-area the overlay *is*, as against `explore_bits`, which is all four slots' reveal bits). Nil, not an empty table, when no zone resolves — a zone with no overlays and no such zone are different facts and both callers branch on it anyway |
| `C_Map.GetAreas`, `C_Map.GetAreaTriggerInfo` | todo — feed shape known | Both are what pfQuest deleted its own tables for, so both are silent functional loss rather than errors, and neither is guessable. `GetAreas()` wants `{ [areaID] = name }` for the **whole** `AreaTable.dbc` (~2700 rows); the model holds only the ~80 rows that have a `WorldMapArea` map, because that is all the map window needs. `AreaTableCatalog::rows` already exists app-side (`benilla-formats/src/area_table.rs`) and `benilla-app`'s `AreaTableRes` is already a live resource, so the work is exactly the `ui_chr_classes.rs` shape this pass just built: one `BTreeMap` feed and a `PostStartup` push. `GetAreaTriggerInfo(id)` wants `AreaTrigger.dbc` **plus a projection**: the caller reads `areaID`, `mapX` and `mapY` (`database.lua:790`), which means resolving the trigger's world position through the `WorldMapArea` rects — `AreaTriggers` is loaded app-side (`area_trigger.rs`) and never reaches the VM, and the projection is `map_proj`'s job, not Lua's. Not built here because each is a new feed and this pass's budget went to the error-producing members; the remaining 22 (nine waypoint members, the layered-art trio, the four-member projection family) are later-era or app-side by nature — except `GetMapInfo` and `GetPlayerMapPosition`, which are 1.12's own globals and already exist bare (`script/worldmap.rs`), so a `C_Map.` spelling of either is an aliasing decision rather than a gap and nothing in the corpus asks for one |
| `C_PlayerInfo.CanUseItem` | done | `compat/classic_api/player_info.rs`, superseding that member's entry in the "ClassicAPI tail" row above. It is the "would the tooltip print this item's requirements in red" gate, and that gate already existed here as exactly one function — `item_stats::item_usable_by_id`, the port of the reference's `0x5ea930` (required level, class, race, proficiency, skill + rank, required spell, honor rank, city rank, reputation standing). So this is the **same function value** `C_Item.IsUsableItem` answers from, under the second name upstream also publishes it under; a test asserts the two agree, because pfUI tints a bag slot from one and its tooltip red lines come from the other, and a second implementation that disagreed would red-tint slots whose tooltip is black. pfUI's own call-site comment (`modules/unusable.lua:18-21`) names the requirements-not-condition split and says it depends on it, which is what `item_usable` already implements. A bad argument answers **false**, not a raise — the hook fires per bag slot — and deliberately not the gate's own "an unpushed player declines to judge, answer usable" default: an unresolved player genuinely cannot be judged and greying the whole bag at login would be worse, but a nonexistent item id is not a judgement call. The namespace's other nine are unbuilt: nothing installed calls one, and the five getters take a modern `PlayerLocation` object whose facts (another player's class by guid, their connected state) are a name cache this VM is not fed |
| `nameplate<N>` / `nameplate<N>target` unit tokens | partial — **recognised, deliberately naming nothing** | `script/unit/mod.rs`'s `classic_api_token_recognised` now takes a `"nameplate"` prefix beside `"focus"`. 206 `Unknown unit name: nameplateNtarget` lines in one session, and the cost was not the lines: pfUI's aggro scanner walks its whole `pfValidUnits` table — which `env/tables.lua:48-49` fills with `nameplate1..40` **and each one's `target`** — calling `UnitExists` on every entry (`api/unitframes.lua:186`), and an unrecognised token raises, which longjmps out of `GetAggroState` entirely. So each of those 206 lines was also an aggro scan that never reached its *party and raid* tokens. Recognition alone fixes that and is the same answer the reference gives for `"raid5"` solo. **Resolution is deliberately not built, and this is the honest half of the row.** Three separate things block it, measured not assumed: (1) `Model::unit` can only turn a GUID into a `UnitState` that some *other* token already names (`unit_by_guid` scans `units_by_lower`), and no feed pushes a snapshot per plate — so `nameplate1` would answer only for a plate that is also your target or a party member, i.e. almost never, and unpredictably; (2) `NamePlates::live()` compacts retired slots out, so its dense rank is **not** slot-stable — a plate's index shifts when an earlier plate dies, and modern WoW's token is slot-bound, so building on `live()` would make `nameplate1` mean a different unit frame to frame; (3) `<token>target` needs the plate unit's `UNIT_FIELD_TARGET`, the same hop the `focustarget` comment in `Model::unit` already records this crate cannot make. A token that names the wrong unit is worse than one that names none, so these name none. What it would take: a per-plate `UnitState` feed (`ui_unit.rs`'s `token_snapshot` is the ready-made builder, but `feed_units` is at Bevy's 16-`SystemParam` ceiling and would need a sub-struct first) and a new `NamePlates` accessor exposing the **pool slot** rather than the dense rank. Note the pool's order is arrival order, not distance: the one sort in the pipeline (`vplates.rs:461`, screen-space distance from a fixed gx point) exists for the overlap solve and is discarded before `sync()` |
| Newly surfaced by the above: `Item`/`ItemMixin`, `GameTooltip:GetGameObject` | todo — measured, not guessed | Both were **masked** before this pass and are reported here so the harness's numbers are readable. Clearing pfQuest's two `database.lua` walls (`:408`, `:886`) moved its abort to `:2241`, `local item = Item:CreateFromItemID(HEARTHSTONE_ITEM_ID)` followed by `item:ContinueOnItemLoad(...)` — modern WoW's `Item` mixin, which pfUI also reaches for (the harness counts `CreateFromItemID` and `ContinueOnItemLoad` at two addons each). **That line is 5 lines from the end of a 2246-line file and no function definition follows it**, so the residual cost is only the locale name-check bootstrap in that last block — every `pfDatabase` function now exists, which is the whole point of the two rows above. Not built because `ContinueOnItemLoad` is an *async* data-load callback and `item.rs`'s header already states why that family is out: `RequestLoadItemData*` needs an app-drained queue that does not exist, and a `ContinueOnItemLoad` that fired synchronously off a cache miss would call back with no data. Separately, `map.lua` now loads, which makes `map.lua:296`'s `GameTooltip:GetGameObject()` reachable for the first time — that is why the harness's pfQuest input-raise count went **2 → 7** while its load errors went 2 → 1: the same one unbuilt method, now hit by a tooltip hook that previously never ran. It is a *widget method* (so `tests/widget_surface.rs`, not the global list) and already carries its reason in `tooltip.rs`: no GameObject subject is recorded at any renderer and there is no object-template cache keyed like `item_templates`. Honest net: pfQuest went from dying at 19% of `database.lua` to dying at 99.8% of it, and from `map.lua` not loading at all to loading and then raising on one tooltip hook |
| `C_Item.GetItemUniquenessByID` | todo — **the fact is here, the signature is not** | Deliberately not built, and not for want of data: 1.12's whole uniqueness story is `ItemTemplateView::max_count`, which `item.rs` already hands out as `maxCount`. What is missing is the **return shape**, and the two candidates are behaviourally different. Upstream publishes `GetItemUniqueness` *and* `GetItemUniquenessByID`, and every other `X`/`XByID` pair in that namespace returns the same thing — which argues the pair is modern WoW's `(limitCategory, limitCount)`, hence `(0, max_count)` here since 1.12 has no `ItemLimitCategory.dbc` at all. But the one installed call site is `C_Item.GetItemUniquenessByID(id) == 1` (`pfUI/modules/itemcount.lua:16`, suppressing stack counts on unique items), which only works if the return is a **single** uniqueness number. Guessing wrong is invisible to the caller in both directions — the pair shape makes that test silently always-false and pfUI prints counts on unique items; the single shape would mislead any modern-shaped caller — which is exactly the failure mode this file's scope rule refuses. Resolving it needs upstream's `docs/API.md`; note the path `docs/classic-api-functions.md` cites now **404s** on `raw.githubusercontent.com` (`brues-code/ClassicAPI` `main`), so re-fetching it is itself a prerequisite task. The compat doc's earlier `GetItemUniqueness` row reached the same "no 1.12 counterpart for the pair" conclusion from the other direction |
| `C_NewItems` (`IsNewItem`/`RemoveNewItem`/`ClearAll`) | todo — reason sharpened, not changed | Left unbuilt, agreeing with the "needs a 1.12-absent subsystem" classification in the tail row above, with the measurement that makes it conclusive: **building it would deliver nothing**. pfUI's module refreshes its glows from `EventRegistry:RegisterFrameEventAndCallback("BAG_NEW_ITEMS_UPDATED", ...)` (`modules/newitem.lua:60`) and benilla fires no such event, so even a perfect `IsNewItem` would never repaint. The tempting cheap version — `IsNewItem` → false, the other two no-ops — is not free either: it is a *positive* claim that a just-looted item is not new, indistinguishable by the caller from a correct one, and it would turn a loud failure into a feature that is permanently and silently off. A real implementation needs app-side state nothing feeds: a container-arrival diff gated on whether the bag UI was open when the item landed, plus the event. Cost of leaving it: an error per bag-slot update while a bag frame is open (`pfUI.newitem:UpdateSlot` is hooked onto `pfUI.bag.UpdateSlot`), which is why the measured count is low — the harness never opens a bag |
| `C_NewItems` (`IsNewItem`/`RemoveNewItem`/`ClearAll`) | done — **floor**, reversing the row below | `compat/classic_api/new_items.rs`. The row below is correct about *function* and is kept: benilla never fires `BAG_NEW_ITEMS_UPDATED`, so the glow would never refresh even with the namespace present, and `IsNewItem → false` is a positive claim about a just-looted slot. What it did not weigh is the cost of the **absence**. `pfUI/modules/newitem.lua:16` indexes `C_NewItems` from inside a bag-slot update that runs on hover, click and drag — so a nil namespace does not skip the glow, it *raises* and takes the rest of that handler with it. Measured the moment every addon began loading cleanly: **7 of 13 addons went dead to the touch on this one name**, against 1 before. "No glow" and "no working bag interaction" are different failures, and this is the same trade the `Totem` row records. `IsNewItem` answers the boolean `false` (not nil — upstream returns a boolean and nil is the one shape a `== false` could tell apart); the two removers are honest no-ops, since there is no marker state they could fail to clear. **Still wrong for a slot that really was just looted** — that is this row. The real feature needs benilla to track bag arrivals across a session and fire the event on the edge; when that lands this file becomes a getter instead of a floor |
| `C_Item.GetItemUniquenessByID` | done — reverses the decline below | `compat/classic_api/item.rs`, one `by_id!` line over `max_count`, whose own doc comment reads "1 prints Unique, N > 1 Unique (N); not the stack size". **The fact was never the problem** — it was declined twice because retail's shape is a `(limitCategory, limitCount)` pair, 1.12 has no limit categories, and upstream's `docs/API.md` truncates before the Item section so reading it settles nothing. What settles it is the **one real caller**: `pfUI/modules/itemcount.lua:16` reads `... or C_Item.GetItemUniquenessByID(id) == 1 then return end`, comparing the *first* return against 1 to mean "unique, draw no count". A limit *category* compared against 1 is meaningless there; the limit *count* is exactly right and answers every case — unique → 1 (skip), unlimited → 0, `Unique (3)` → 3 (draw, since three may be held), all three pinned by test. **One value, not a pair**: inventing a category id for a game with no categories is the part that would actually be wrong. Declining cost 27 raises per session on plain mouseover, the same trade the `Totem` and `C_NewItems` rows record |
| The modern nameplate contract: `NAME_PLATE_CREATED` / `NAME_PLATE_UNIT_ADDED` / `NAME_PLATE_UNIT_REMOVED`, slot-bound `nameplate<N>` and `nameplate<N>target` | done — **this is why pfUI was not styling nameplates at all** | Supersedes the `nameplate<N>` row above, which was right about the symptom and wrong about one of its three blockers. The user-visible fault was total: `pfUI/modules/nameplates.lua` registers these three events (`:498-500`) **and nothing else** — there is no `WorldFrame` child scan anywhere in that 1936-line file — and benilla fired none of them, so pfUI's module never received a single plate and every plate drew as benilla's own. All six of its styling paths are `C_NamePlate.GetNamePlateForUnit(arg1)` over the token those events carry. Built in `benilla-ui`'s `script/nameplate.rs` beside the existing 1.12 widget pool, **not** in a feed system of its own, and that is the central design call: the token, the plate and the event edge are one state machine, and the correct order inside a single tick is (1) fire every removal while its token still names the departing unit *and* its plate is still findable, (2) free those slots, run the widget sync, claim new slots, push every live snapshot, (3) fire `NAME_PLATE_CREATED` then `NAME_PLATE_UNIT_ADDED`. Split across two systems, step 1 lands after the plate is already retired, and pfUI's removal handler is `local plate = GetNamePlateForUnit(arg1) if plate then visiblePlates[plate] = nil end` (`:611`) — a nil plate there leaks that plate into its visible set for the rest of the session, with no event left to take it out. Its own source comment states the dependency ("UnitGUID still resolves inside the handler (the slot is freed after dispatch returns)"). **On blocker (2), slot stability, which the old row called the heart of the problem**: the token slot space is a new `NamePlates::token_slots` (`Vec<Option<u64>>`, guid per slot, lowest-free claim) and is deliberately *not* the widget pool index. A unit keeps its slot for the life of its plate; a slot is freed only after its removal has been dispatched. The pool cannot serve as the token space because the pool recycles a slot in the very tick it is freed — `sync`'s own "retire first, so a departing unit's slot is free for an arriving one", the reference's single free list — which would make one index mean two units inside one dispatch. Nothing an addon can observe ties the two numbers: `GetNamePlateForUnit` is token → GUID → `frame_for_guid`, never token → pool index. `NamePlates::live`'s dense rank is still the wrong answer for the reason the old row gave, and a test proves it — three plates up, the *middle* one dies, and the third must still be `nameplate3`. **On blocker (1), the per-plate snapshot**: `PlateState` became `PlateFeed { state, unit, unit_target }` and `sync_nameplates` takes that. One struct, not two parallel slices, so the plate an addon styles and the unit its token names are the same unit by construction. The snapshots come from `ui_unit.rs`'s own `token_snapshot` body, extracted into `SnapshotCtx::full` and now shared with `vplates.rs` — one body for `"targettarget"`, `"npc"`, `"focus"`/`"focustarget"` and the plate pair, so no two of them can come to disagree about one unit. Built in `drive_vplates`' own gate loop rather than a second system, because a second system re-deriving the plate set would be a second gate: the first time the two disagreed, a token would name a unit with no plate. **On blocker (3), `<token>target`: the old row was wrong — it is reachable and is built.** `UNIT_FIELD_TARGET` is a plain descriptor field (`unit_target()`), and the app has made exactly this hop for `"targettarget"` since that token existed; what the `focustarget` comment in `Model::unit` records is that *benilla-ui* cannot make it, which is a statement about the VM crate, not about the client. pfUI needs it: its aggro scanner walks every `nameplate<N>`/`<N>target` pair in `pfValidUnits` with `UnitExists`/`UnitIsUnit`/`UnitCanAttack` (`api/unitframes.lua:186`), which is how a nameplate drives the aggro glow on a unit frame. `nameplate<N>targettarget` is **not** built: it is one more hop for a third snapshot per plate (120 a frame at 40 plates) and the one scanner that reads it already scores through `<N>target`. **Prefer absent over wrong, three places.** A plate whose unit the app could not snapshot names *nothing*, not a blank unit — `UnitExists` answering true for a token with no GUID, no name and no health is undetectable by the caller, and a zero GUID would additionally make `Model::unit`'s raw-GUID fallback resolve `"0000000000000000"` to it. `UNIT_FIELD_TARGET`'s zero ("targeting nothing") is rejected before the object-manager lookup rather than after. And a free slot's token names nothing rather than the last unit that held it. **`NAME_PLATE_CREATED`'s `arg1` is a frame**, the one event in this client whose argument is a widget, so `ScriptValue` gained a `Frame(u32)` variant carrying the arena id — still plain data, no mlua handle, so the no-persistent-`Function`-handles rule (`LUAI_MAXCSTACK`) is untouched. It resolves through the cached wrapper (`0x701bd0`), because pfUI guards on `registry[arg1]` object identity and parents its whole overlay to that table; a fresh table per fire would build a second overlay per plate and lose it. **Not built, deliberately**: `UNIT_AURA`, `UNIT_FLAGS` and `UNIT_SPELLCAST_*` do not fire *for* `nameplate<N>` tokens, though pfUI's module has arms for all of them (`:628`, `:651`, `:665`, `:681`). Those are field-transition events and would mean running `ui_unit.rs`'s `fire_transitions` 40× a frame; without them pfUI falls back to its own throttled `OnUpdate`, which it has and which is its no-ClassicAPI path, so the module works — it just refreshes on a throttle instead of on an edge. Tracked as its own item, not folded in here. **Harness: unchanged at 11/13 load clean, 10/13 session start, 10/13 survived use — and that is the honest reading, because `examples/addon_harness.rs` drives no world, no camera and therefore no plate, so it cannot see this feature at all** (it never calls `sync_nameplates`; `grep` finds no `nameplate` in it). The end-to-end check it cannot make is instead a test: `script/tests/nameplate_tokens.rs`'s `pfuis_own_oncreate_body_runs_on_the_frame_the_created_event_hands_it` transcribes pfUI's `OnCreate` (`:756-897`) — `parent:GetChildren()` positionally, the six regions by index against its own `NAMEPLATE_OBJECTORDER`, `DisableObject` on each, `HookScript("OnValueChanged")` on the health bar, the raid icon reparented onto its own frame, `SetScript("OnUpdate", nil)` — and then its `_UNIT_ADDED` body, and asserts the module reaches the end on every plate. **Ambiguity cost: zero, measured.** `Update (actionable)` is 5581 against a ceiling of 5581, unmoved, so `UPDATE_ACTIONABLE_CEILING` is untouched. No new system (the work is inside the existing VM-holding `drive_vplates`, so `every_vm_holder_in_update_declares_its_side_of_the_tick` sees no new holder), and the four new `PlateWorld` fields are all read-only (`Res<GuidIndex>`, `Res<ChrClassTable>`, one `Query<(&ObjectStore, Option<&Transform>), With<Guid>>`), which Bevy does not count against another reader; `WOW_AMBIGUITY_DUMP=1 … | grep drive_vplates` gives 48 pairs, every one a `Transform`/visual writer the plate loop's pre-existing queries already paired with, and none naming `GuidIndex` or `ChrClassTable`. No new benilla-app file, so `ui_script_wall`'s game-file count stays at its pre-existing 43. No new bare Lua globals (`C_NamePlate` already existed) and no new widget methods, so neither `reference_surface.rs` nor `widget_surface.rs` changes; the three event names are modern, absent from `reference/1.12-events.tsv`, so `event_shape_gate` skips them as it does `UNIT_CASTEVENT` |
| Per-`nameplate<N>` field events (`UNIT_AURA`, `UNIT_FLAGS`, `UNIT_SPELLCAST_*`) and `nameplate<N>targettarget` | todo — reachable, costed, deferred | Split out of the row above rather than folded in, because these are the measurable remainder of that feature and nothing else blocks them. pfUI's nameplate module has an arm for each (`modules/nameplates.lua:628` `UNIT_FLAGS`, `:651`/`:665` the cast pair, `:681` `UNIT_AURA`), each guarded by `strfind(arg1, "^nameplate")`, and each only sets a dirty flag that bypasses its own throttle — so their absence costs *latency*, not function: the module falls back to the throttled central `OnUpdate` it keeps for exactly the no-ClassicAPI case, which is why the plates style correctly without them. The work is not a binding: `UNIT_AURA` and `UNIT_FLAGS` come from `ui_unit.rs`'s `fire_transitions`, which diffs a token's previous snapshot against its current one, and running that per plate means 40 snapshot diffs and 40 memo entries a frame on top of the 40 builds the token feed already does — a real per-frame cost for an earlier repaint, which wants measuring against a live session rather than guessing. The cast pair additionally needs `C_Spell.UnitCastingInfo` / `UnitChannelInfo`, which the "ClassicAPI tail" row above still lists as unbuilt (pfUI's `PollCastInfo` calls both), so a cast event with no way to read the cast behind it would fire into a handler that learns nothing. `nameplate<N>targettarget` is one more descriptor hop for a *third* snapshot per plate (120 a frame at 40 plates); the only caller is pfUI's aggro scanner, which reads it as the second of two terms and already scores through the first (`nameplate<N>target`, built), so the token currently names nothing — recognised, as the prefix rule has made it since the earlier pass |
| `IconDataProviderExtraType` | todo — the constant is the smallest part | Not built, because installing it fixes nothing and the values are unverifiable. pfUI only ever passes it *through*: `CreateIconPicker(name, parent, extraType, ...)` hands it straight to `CreateAndInitFromMixin(IconDataProviderMixin, extraType)` (`api/ui-widgets.lua:1288`), and the picker then calls `provider:GetNumIcons()`, `:GetIconByIndex(i)`, `:SetIconTypes({ IconDataProviderIconType.Spell })` and `:Release()`. So `IconDataProviderMixin`, `IconDataProviderIconType` and `CreateAndInitFromMixin` are all absent too (the harness lists `CreateAndInitFromMixin` among its missing globals), and the mixin itself needs an **icon catalog** — an enumeration of every `Interface\Icons` texture in the patch chain — which this VM has no feed for at all. Installing the enum alone moves the raise from module scope into `EnsureProvider`. And the values cannot be taken from the one call site, which only reads `.Spellbook` and `.Equipment` as opaque seeds: modern WoW builds this through `EnumUtil.MakeEnum` (1-based) where a plain table literal would be 0-based, and nothing available here distinguishes them. Two call sites, `modules/macroicons.lua:36` and `modules/equipmentmanager.lua:388`; both lose an icon picker, neither loses anything else |
| `C_Map.GetMapOverlays` — the `tiles` array | done — the shape the caller actually reads | Supersedes the `Map (C_Map)` row above on this one member. The function existed and was returning every field *except* the one pfUI's reveal pass walks: `modules/mapreveal.lua:151` is an unguarded `for _, tile in ipairs(overlay.tiles) do`, so "reveal unexplored map" raised `bad argument #1 to 'ipairs'` on the first row and drew nothing. Each cell now carries `file`/`width`/`height`/`texCoordX`/`texCoordY`/`offsetX`/`offsetY` — exactly the seven the call site hands `SetTexture`/`SetSize`/`SetTexCoord`/`SetPoint`, and no others. **The grid is the reference's own**, `WorldMapFrame.lua:112-159` off the player's chain: 256-px cells, row-major numbering from 1, the remainder cell on the last row and column. **The file sizes are measured, not predicted**, through the `TextureSizeProbe` `ui_script/lifecycle.rs` already installs — and that is the whole reason the member needed work rather than a rename, because this install's art is **not** the reference's: every `Interface\WorldMap\<Zone>\` overlay is re-exported at 2x. Measured over the whole table: **684 of 707 rows ship tile files whose dimensions are exactly 2x what the stock loop assumes, and not one matches 1x**. The stock loop survives that only because its `span / assumedPad` fraction is scale-invariant; it shears the moment a shipped pad is not the assumed one times that factor, which is what pfUI's own comment warns about and names (`Icepoint/KANEQNUUN`). So the per-overlay factor is read off tile 1 and every fraction is taken against the real denominator. Verified on real art, not a fixture: `world_map_tests.rs`'s `pfuis_reveal_body_tiles_the_real_alterac_overlays_rects_exactly` runs the addon's loop over Alterac's 16 shipped rows with the live probe and pins `GALLOWSCORNER` at the rect's 183x185 with a 366/512 crop — 183/512 if the factor is missed. **What this still cannot do**, stated because a caller cannot tell: the grid *shape* comes from the DBC rect, because a power-of-two pad bounds its content without determining it — a 1-wide/2-tall row (`Alterac/CORRAHNSDAGGER`) and a 2-wide/1-tall one ship indistinguishable pad sequences, so fitting the grid to the files alone misreads it. 23 of the 707 rows have art that disagrees with their rect, in three shapes: 6 ship **fewer** files than the grid asks for (those cells are **omitted** rather than listed, so a caller never acquires a texture for a file that is not there), 3 ship **more** (ignored — and 121 further rows ship extras past a grid that otherwise matches exactly, so appended files are ordinary in this data rather than a signal), and 14 ship the right *number* of files at the wrong *sizes* — `KANEQNUUN` among them, which has a sliver column the rect rounds away entirely and whose own tiles are trimmed on the other axis too, so no consistent grid fits it at all. Those 14 keep the rect's geometry with the measured denominator, which is undistorted-and-clipped rather than stretched, and is as close as a pad that bounds its content can get. Cost: one texel probe per tile per zone, memoised by path in the existing probe (~20-40 ms on the first open of a zone with overlays, nothing after); a probe-less VM (a bare `UiScript`, the addon survey) gets an empty `tiles` array, which is still an array |
| `C_Container.GetContainerItemCharges` (third entry) — **and why pfUI's bag loop is not the bug it looks like** | done — a reversal, and the earlier reason was looking in the wrong place | Supersedes the two `todo, blocked` rows above. The recorded reason was that nothing in **`benilla-formats`'** item template says which of an item's five spell-trigger slots is a consumable charge pool — true, and irrelevant: item templates do not come from a DBC here, they come over the wire. `benilla-protocol`'s `ItemSpellEntry` carries all five blocks with their own signed `SpellCharges`, so "which block is the pool" is answered by the block itself, and `ui_items/feed.rs` was **already** making exactly that choice — the tooltip's "N Charges" line has been printed off it all along (`charges_count`, the port of the builder's `0x52d8a0` gate). All that was missing was carrying the *instance's* countdown of the chosen block onto `ContainerSlot`. Now `charge_pool` returns the block and the two readers take different halves of it (the tooltip the template's full pool, the bag verb the live `ITEM_FIELD_SPELL_CHARGES + index`), so they cannot come to disagree about which block an item's charges live in. **The second half of this row is the fault that was reported as separate.** `pfUI/modules/bags.lua:210` raising `attempt to index field '?'` while looping `for bag = -2,11` over `pfUI.bags[bag].slots` is **not** an independent bug and needs no client-side special case: `pfUI.BACKPACK` and `pfUI.BANK` union to exactly `{-2..11}`, `CreateBags` creates a frame for every id in its list **unconditionally** (`:313`, before any `GetContainerNumSlots` read), and both calls run from one `PLAYER_ENTERING_WORLD` handler (`:133`, `:136`). So nothing about a real client's `GetContainerNumSlots`, its keyring at bag -2 or its bank bags answers differently — the loop is safe there because the table is complete. It was incomplete *here* because `:452`'s `if charges > 1` raised **inside** `CreateBags`' own `UpdateSlot` call (`:322`), aborting the handler before line 136 ever ran and leaving `pfUI.bags[-1]` and `[5..11]` absent for the next `BAG_UPDATE`. One nil return, two reported faults; the cascade is visible in `logs/errors_2026-10-07_16-40-25.log:327-339`. Hence the shape rule here: a **number for every `(bag, slot)`**, 0 for an item with no pool, an empty slot or an absent bag — the same 0-not-nil choice `GetContainerNumFreeSlots` already takes, and all three are true statements. **What is chosen rather than confirmed**: the arithmetic. "Uses left" is the member's documented meaning, but the other plausible candidate is `stackCount x usesPerItem`, and the two differ for a *stack* of charged items. That is safe here and the safety is checked rather than assumed — pfUI reaches the verb only inside `if count == 1`, where the candidates coincide, and only ever tests `> 1` (`container.rs`'s `container_item_charges_answers_a_number_for_every_slot_so_pfuis_bag_loop_cannot_raise` transcribes that block). SuperWoW's own `GetContainerItemInfo` negative-stack-count row above is blocked on the *same* mistaken reason and should be re-read next to this one |
| `GameTooltip:GetGameObject` / `HasGameObject` | done — a deliberate reversal, same mechanism as `GetUnitGUID`, 17x the cost | The `Newly surfaced by the above` row records this as `todo` with two reasons. One was right and is now fixed the way `GetUnitGUID`'s was; the other was simply wrong. **Right**: nothing recorded a GameObject *subject*, and re-deriving one at read time would answer about whatever the pointer is over *now*, where the getter promises the object the plate on screen is describing. Fixed by recording it at build time — a third `TooltipSubject::GameObject { object_id, name }` variant written by `world_tooltip_gameobject` and dropped by `clear_content` with the lines it described, exactly the `TooltipState::unit_guid` shape. **Wrong**: "there is no object-template cache keyed like `item_templates`". `benilla-app`'s `GameObjectTemplates` is a `QueryCache<u32, GoTemplate>` keyed by precisely that entry, and `ui_tooltip/mod.rs` was already holding the resolved template *and* the guid in hand when it called over to build the plate — only the id was being dropped at the seam. Built because the absence cost **236 raises in one play session**, seventeen times the 14 that justified `GetUnitGUID`, and for the same structural reason: pfQuest hangs its reader on a frame **parented to** `GameTooltip` (`map.lua:253`), so every tooltip that becomes visible fires it — unit plates, item plates, pfUI's xp bar, pfQuest's own tracker rows. Shape pinned by the live call site, not by memory: `map.lua:296` is `local _, oid = GameTooltip:GetGameObject()` feeding `pfMap.tooltips_object[oid]`, so it is `GetUnit`'s two-value `(name, id)` with the entry in the token's place and **no third value**, nothing pinning one. The id is `OBJECT_FIELD_ENTRY` and deliberately not the guid: that is what the caller's own comment at `:294` asks for ("sourced from the spawn-packet template field rather than parsed out of a GUID") and the only thing a static node index can be keyed by — a per-spawn guid matches nothing. The corpse plate borrows the same builder for its one gold line and records **no** subject, so `HasGameObject()` stays false there. The test fails against three rejected designs, not merely against absence: `tooltip_anchor_tests.rs`'s `pfquests_own_tooltip_hook_reads_the_object_entry_off_the_plate_the_world_hover_built` transcribes the addon's `OnShow` body, and a missing method raises at the call, a name-only return leaves `oid` nil so the index is never reached, and a guid in the id's place matches nothing. Widget method, so `tests/widget_surface.rs`'s `ALLOWED_BEYOND`, not the global list. **Honest correction to that earlier row's framing**: these 236 raises were *not* why pfQuest showed no tracker and no icons. `script/event.rs` records a handler error rather than re-raising it (`:157-171`), so the raise only truncates the tail of pfQuest's own `OnShow` — it costs the addon its GameObject tooltip annotations and 236 log lines, nothing more. The icons had a different cause; see the `GetQuestLogLeaderBoardID` row below |
| `GetQuestLogLeaderBoardID` + `C_QuestLog.GetQuestDetails` — **this is why pfQuest drew no tracker and no map or minimap icons** | done — two reversals, one of them the actual blocker | `compat/classic_api/quest_log.rs`. Both were refused in that file's header for reasons that have to be separated, because only one of them was about data. **`GetQuestLogLeaderBoardID`**: the stated reason was that `QuestLogObjectiveView` carries `kind`, `text` and the `cur`/`req` pair but no creature/object/item id, "so there is nothing to return". True of the view and untrue of what fed it — `ui_quest_log.rs`'s two line builders had `ReqCreatureOrGOId` and `ReqItemId` in hand when they formatted the sentence and were discarding them. The view now carries `QuestLogObjectiveView::id`, with the wire's `0x80000000` GameObject marker **stripped** (the bit is what `kind` already says; leaving it in would make every object id a nonsense 2-billion number). **Why this matters far more than its 0 logged raises suggest.** `pfQuest/database.lua:1470` calls it *unguarded*, inside `pfDatabase:SearchQuestID` — the one function that turns each quest in the log into map and minimap nodes — in a `for i = 1, GetNumQuestLeaderBoards(qlogid)` loop that this client's own objective count makes non-empty. So for any quest in the log with objectives the nil global raised and `SearchQuestID` returned before it handed back its map table: no pins, no minimap icons, and a tracker with nothing to list. It did not appear in the error log because the loop only runs once a quest with objectives is in the log; the 236 `GetGameObject` lines were the loud symptom of a different, harmless gap. The id is the function's whole point — pfQuest sorts by it into `parse_obj["U"]`/`["O"]`/`["I"]` — so the test transcribes that scan (`pfquests_node_builder_scan_sorts_real_objective_ids_into_its_unit_and_item_tables`) and fails against a nil global, a 0 id and an unstripped marker alike. Argument order is the stock verb's on purpose: the addon calls the two side by side on the same pair (`database.lua:1469-1470`, `map.lua:366-367`). **`C_QuestLog.GetQuestDetails`**: refused as one of four probes of a standalone `CMSG_QUEST_QUERY` cache. That classification is right for the other three and wrong for this one — both live call sites ask only about quests they already walked out of the log by an id `GetQuestIDForLogIndex` gave them (pfUI `modules/questitem.lua:5`, pfQuest `database.lua:732`), so the honest subset is the whole of what is asked, and nil off the log is a branch both callers already take. Shape from the call sites, the only specification available: `title`, `level`, `objectives` (the objective **paragraph**, because `GetQuestText(id, "O")`'s other branch is one shipped locale string and a list there would be the wrong type), `description`, and `requirements`, an `ipairs` array of `{ kind, id, count }` plus the `have`/`finished`/`text` the row already knows. The `id` is what makes pfUI's module do anything at all — it gates on `req.kind == "item" and req.id and req.id > 0` — so without the feed change above it would have been a verb that never fired. 4 raises for `GetQuestDetails`, and pfQuest's own quest-text reader stops falling back to its shipped locale table for quests in the log. `RequestLoadQuestByID`, `IsQuestDataCachedByID` and `GetTitleForQuestID` stay unbuilt for the original reason, unchanged |
| `UnitCanAssist` | done | `script/unit/bindings.rs`, beside `UnitCanAttack`/`UnitIsFriend`/`UnitCanCooperate` — **not** in `compat/`, because it is a real 1.12 verb (`reference/1.12-globals.tsv:18496`, `0x516bb0`, registered at `.data 0x8504c8`) and so needs no `allowed_beyond_1_12` entry; adding one would fail `the_exception_list_has_no_dead_entries`. It was simply never installed, and the cost was **649 raises in one session, the largest single count in the log**: `pfUI/modules/nameplates.lua:14` captures it as a file-scope upvalue, so the local stays nil for the module's life, and `:214` is an early-out inside the per-plate combat-tint path — every raise aborted one plate's styling partway. `libs/libpredict.lua` uses it three more times as the heal-prediction self-cast switch. All four call sites read a single value for truthiness with no destructuring, so `flag(bool)` (1 or nil, never a Lua boolean) is the whole contract. The predicate is `CanAssist`'s own three terms (`0x6066f0`), spelled the same way `benilla-app`'s port of the same engine function already spells them (`target/relations.rs`'s `can_assist`, which gates `UnitBuff` visibility) so the Lua verdict and the engine's cannot disagree about one unit: `UNIT_FLAG_NOT_SELECTABLE` clear, a reaction of at least `UnitReaction`'s 1-based 5 — the same cut `UnitIsFriend` takes, and the internal `>= 4` the engine applies plus the 1 it adds at `0x51683e` — and, for a unit that is not player-controlled, its PvP bit. That third term is the one a reaction-only stand-in gets wrong, and it is why a priest cannot heal a quest giver; a test enumerates all three. Two narrowings, each inherited from what `UnitState` carries rather than chosen: `IsPvP` reads the *owner's* flag first (`0x5ee5a0`) and the snapshot carries `owner` as a guid with no flags beside it, so a hostile minion that is not itself player-controlled reads its own bit (a player's pet carries `UNIT_FLAG_PLAYER_CONTROLLED` and takes the arm above, which is the case that matters); and the reference's player-controlled arm reads an unnamed `[obj+0xe68]` record that is not ported app-side either, so such a unit passes. `CanAssist(P, P)` is true in the reference (`0x6061e0` answers 5 for a unit toward itself) but every feed site holds the reaction *toward* the player, leaving the player's own snapshot at 0 "not fed", so a guid compare restores that one answer instead of leaving it silently nil |
| `MouselookStart` / `MouselookStop` / `IsMouselooking` | partial — `IsMouselooking` is real, the pair are documented no-ops | `script/pointer.rs`, beside `GetCursorPosition`/`GetMouseFocus`; all three are 1.12 engine verbs (`reference/1.12-globals.tsv:11821`, `:11822`, `:10611`), so no surface exception. `IsMouselooking()` is **backed by the real camera rig**: `CameraControl::mouselooking` — the reference's own `[cam+0x90] & 1` (set `0x50fe41`, cleared `0x50fddd`), which is `freelook`, a right-held turn or a both-button run and deliberately **not** a left-button orbit — pushed each tick as a new `SelfMovement::mouselooking` field. That rode into `ui_unit.rs`'s existing `feed_self_movement`, a system that already holds the VM, for **zero measured ambiguity cost**: `WOW_AMBIGUITY_DUMP=1` shows three new pairs naming `feed_self_movement` and the actionable total stays at 5581, so `UPDATE_ACTIONABLE_CEILING` is untouched. **The pair do not start or stop a look session, and that is a behavioural deviation rather than an absent value, so it is stated plainly.** benilla's mouse-look is not a mode the engine can be put into from outside: it is latched per frame from the buttons *the world owns* (`player/camera.rs`'s `latch_world_mouse` then `run_look_session`), the session begins on a world press and ends when that press is released, and a press captured by a frame is dropped before the latch sees it. A Lua `MouselookStart()` has no press behind it and therefore no release edge either, so forcing the flag on would leave the camera turning with nothing able to stop it — worse than doing nothing, and not what the reference does, where the call joins a session the hardwired `BUTTON2` binding owns and that binding's release ends. `bindings/commands.rs` records the same fact from the other side (`TURNORACTION` declared absent, "right-button mouse-look is hardwired, not routed through a binding"). The one corpus caller is pfUI's nameplate right-click emulator (`modules/nameplates.lua:1899-1934`), which calls `MouselookStart()` on a plate's `OnMouseDown`, polls `IsMouselooking()` to tell a drag-look from a click, and synthesises the click once the poll says no look is running. The nil global aborted that handler **before** it armed the poll, which is why right-clicking a pfUI nameplate did nothing at all; with these installed the poll runs and reads false, which is the truth, because the press that armed it was captured by the plate frame and so is a press the world never owned. 2 raises, and a feature back. Making the pair real needs a look session the VM can open and close — a camera state-machine change, not a binding. `script/tests/input.rs`'s `pfuis_nameplate_right_click_emulator_arms_and_then_synthesises_the_click` transcribes the emulator and fails against the absent global |
| `C_PlayerCache` (`RememberPlayer`, `GetPlayerInfoByName`, the four enable toggles) | done — the store's writer and its reader are the same addon | `compat/classic_api/player_cache.rs`, superseding this member's entry in the "ClassicAPI tail" row above, which classified it as needing a 1.12-absent subsystem. It needs no feed at all, and the reason is worth stating because it is the thing that makes the one unverifiable part unverifiable-but-safe: pfUI **fills** the cache itself from every roster, inspect and whisper scan it already runs (`libs/libunitscan.lua:42-47`, `RememberPlayer(guid, name, class, UnitRace(unit), UnitSex(unit))`) and **reads it back** by name to colour a player link in chat (`modules/chat.lua:830`). So every value here is the caller's own, round-tripped — nothing derived, inferred or invented. The one thing that could be wrong is which return slot carries the class token, and it cannot be, because that slot carries exactly the argument the caller named `classToken`. Return order is `GetPlayerInfoByGUID`'s and is pinned by that call site's destructuring rather than by memory: `local _, class, _, raceKey, sex = ...`, five values with the class token second and the race key and sex fourth and fifth. The two slots the store has nothing for answer **nil rather than a guess** — slot 1 is the *localized* class name and slot 4 the *English* race key, where `RememberPlayer` is handed a class token and `UnitRace`'s localized first return, and faking the other spelling of either means a reverse lookup through a localized string, wrong on any non-enUS realm. A miss answers **no values at all**, which is what lets the caller's `if not class then class = GetUnitInfo(real) end` fall through to its own scan instead of colouring with an empty string. The honest limits: benilla's `names::NameCache` is guid→name only, so a player this session never scanned is absent even if they are standing in front of you, and nothing persists across a logout where upstream's hooks the client's own cache and does. The four toggles are preference state with nothing downstream, exactly as `container.rs`'s bag-sort pair is (upstream's gate the DLL's background name scan; this client runs none), both defaulting **on** so an addon that gates on `IsEnabled()` is not told the store it can write to is closed. 7 raises. `GetPlayerInfoByGUID` and `UnitNameFromGUID`, the two bare siblings, stay unbuilt — neither is called, and a guid-keyed class/race lookup genuinely has no backing here |
| `C_Item.GetItemUniquenessByID` (restated) — the 404 was a wrong branch | todo — reason sharpened to something actionable | No change to the decision; the row above is still right that the *fact* is here (`ItemTemplateView::max_count`) and the **return shape** is not, and that guessing is invisible to the caller in both directions. What is new is that the prerequisite it named is half done. Upstream's `docs/API.md` does not 404 because it is gone — it 404s because the path cited there is on `main` and the repository's default branch is **`master`**. `brues-code/ClassicAPI` is public, its tree is readable, and the two files that answer this question outright are `src/item/Uniqueness.cpp` and (for the charges row above) `src/item/Charges.cpp`. It is still `todo` because the fetcher available in this pass could not read them honestly: `docs/API.md` resolves on `master` but is **truncated before the Item section**, and the summariser demonstrably confabulates past the cut — asked for the source tree it invented directories (`src/romance`, `src/witch`, `src/worship`) that cannot exist in a WoW API DLL. Anything it "quoted" past the truncation is therefore unusable as a signature, which is exactly the standard this row was written to protect. Next pass: read those two files directly (a git clone or an authenticated API read, not a summarising fetch) and the shape falls out of the `Push*` calls and the `return N`. One raise, `pfUI/modules/itemcount.lua:16` |
| `C_NewItems` (restated) — re-verified, unchanged | todo — the objection survives new information | Re-read against the live log rather than re-decided, and the two reasons the row above gives both hold. (1) benilla fires no `BAG_NEW_ITEMS_UPDATED`, and pfUI's module refreshes its glows from `EventRegistry:RegisterFrameEventAndCallback` on exactly that event (`modules/newitem.lua:60`), so a perfect `IsNewItem` would still never repaint. (2) The cheap version is a *positive* claim that a just-looted item is not new, indistinguishable by the caller from a correct one, which turns a loud failure into a feature that is permanently and silently off — the same objection that keeps `GetItemUniquenessByID` out. What the upstream tree would add, for whoever builds it: `src/item/NewItems.cpp` is the file to read, on `master`, and the event is upstream's own to fire — so firing it is part of the job, not an excuse not to do it. 3 raises, and they are low because the harness never opens a bag |
| `IconDataProviderExtraType` (restated) — re-verified, unchanged | todo — still fixes nothing on its own | Checked against the current surface rather than re-argued: the row above's claim still holds in full. `IconDataProviderMixin`, `IconDataProviderIconType` and `CreateAndInitFromMixin` are all still absent (the addon survey still lists `CreateAndInitFromMixin` among its missing globals), pfUI still only passes the constant *through* `CreateIconPicker` into `CreateAndInitFromMixin(IconDataProviderMixin, extraType)` (`api/ui-widgets.lua:1288`), and the mixin still needs an enumeration of every `Interface\Icons` texture in the patch chain that no feed provides. Installing the enum alone moves the raise from module scope into `EnsureProvider`, which is not a fix, and the values are still unavailable from the one call site, which reads `.Spellbook` and `.Equipment` as opaque seeds. 2 raises, both an icon picker neither call site can show anyway |
| `HEARTHSTONE_ITEM_ID` — **this, not the quest verbs, is why pfQuest's tracker and icons were still blank** | done — one global, and it turns the whole addon on | `compat/classic_api/container.rs`'s `install`, beside `PlayerHasHearthstone`/`UseHearthstone`, which is where modern FrameXML declares it; `reference/1.12-globals.tsv` has no row for it. **The seven stock quest-log verbs were never the problem.** Measured with the harness read-back probe (`--probe pfQuest --eval …`), which is the only instrument that could see this: `GetNumQuestLogEntries()` answered `3, 2` for the seated log, `GetQuestLogTitle(2)` answered `The Fargodeep Mine, 10, nil, nil, nil, nil`, and forcing `pfDatabase.localized = true` by hand made `pfQuest:UpdateQuestlog()` return `change=true` and fill `pfQuest.questlog` with `62=The Fargodeep Mine/2 176=Kobold Candles/3` — the whole chain below the gate was already correct. The gate: `database.lua:2215-2246`, the last block of the last file of pfQuest's `<Include>`, decides whether the server's locale matches its shipped databases by comparing the Hearthstone's live name against `pfDB["items"][loc][HEARTHSTONE_ITEM_ID]` — and `pfDatabase.localized = true` is set *inside* that comparison's `if`. With the global nil, `C_Item.IsItemDataCachedByID(nil)` is false, `Item:CreateFromItemID(nil)` builds an **empty** item whose `ContinueOnItemLoad` poll can never resolve, and the flag stays nil for the session. `quest.lua:352` — `if not pfDatabase.localized then return end` — is the first statement of pfQuest's `OnUpdate`, so every frame returned before `UpdateQuestlog`, before `SearchQuests`, before the queue drain that calls `SearchQuestID`: no tracker rows, no map pins, no minimap icons, for the whole session. **Silent by construction**, which is why it outlasted two earlier passes: reading `t[nil]` is legal Lua, a callback that never fires raises nothing, and `nil == nil` in pfUI's two comparison sites (`libs/libbagsort.lua:19`, `modules/itemcount.lua:16`) is a branch that is simply never taken. The value is not from memory — `container.rs` already held the same const for its two hearthstone verbs, and pfQuest's own shipped table is `[6948] = "Hearthstone"` (`db/enUS/items.lua:5642`), indexed *by* this global, so a wrong id would miss the key and leave the flag nil just as surely. The test transcribes that block whole (`pfquests_locale_check_sets_its_run_gate_from_the_hearthstone_the_bags_hold`) and fails against a nil global and a wrong id alike. **A note on the instrument**: the harness *survey* is blind to this entire class of fault and its table is byte-identical before and after the fix — 13/13 load, 13/13 session, 13/13 UI probe, 10/13 survived use, and the missing-globals ranking never listed `HEARTHSTONE_ITEM_ID` because the scan ranks names that are *called or indexed*, and this one is only ever compared or used as a table key. Only `--probe`'s read-back found it |
| `C_CreatureInfo` reaches every VM, not just the boot one | fixed | `ui_chr_races.rs`/`ui_chr_classes.rs` fed their tables from a **`PostStartup`** system — once, at app boot — so the VM that existed then got them and no other. World entry and `/reload` each build a *fresh* VM, which saw an empty `C_CreatureInfo`. Not cosmetic: pfQuest builds its race and class bitmasks at **file scope** (`database.lua:402-413`) and `GetBitByClass` has no fallback (unlike `GetBitByRace`), so an empty table made it answer nil and `bit.band(…, nil)` raise in `QuestFilter` (`database.lua:1707`) **every frame** — 380 raises in one real session, with `SearchQuests` aborting before its queue drain. That is the FPS collapse the user reported, the missing map icons, and the tracker that only filled when some other path happened to populate it. Each feed's body is now a `seed_*` function the VM-construction path in `ui_script/lifecycle.rs` calls directly — seeded **there** rather than by moving the systems to `Update`, because pfQuest reads the tables at file scope, so a push one frame later is a push too late. A test transcribes pfQuest's own file-scope loop and was verified to report an empty bitmask (`left: 0, right: 1`) without the seeding |
| Harness fixture: `C_CreatureInfo`'s race/class tables, the Hearthstone's item template, and a zone | done — three states the live client always has and the harness never did | `addon_harness/mod.rs`'s `seat_a_session`. Not client code; recorded here because each one was hiding a feature the harness therefore could not reach, and two of them looked like client faults. **Race/class tables**: the live client pushes them once in `PostStartup` off the player's own `ChrRaces.dbc`/`ChrClasses.dbc` (`ui_chr_races.rs`, `ui_chr_classes.rs`); the harness seated none, so pfQuest's `for id = 1, 32` walk (`database.lua:402-412`) built empty `pfDB.bitraces`/`bitclasses`, and `GetBitByClass` — which unlike `GetBitByRace` has **no fallback** — answered nil, which reached `bit.band(…, nil)` in `QuestFilter` (`:1707`). That raise aborts `SearchQuests` at `quest.lua:383`, which runs *before* the queue drain in the same `OnUpdate`, so it also cost every `SearchQuestID` map node, and `updateQuestGivers` is only cleared after the call, so it re-raised every frame. Seated from this crate's own `ui_unit::race_names`/`class_names`/`race_faction_group` rather than a second copy, so the fixture cannot disagree with its own `UnitRace`/`UnitClass`; the 1.12 class gaps at ids 6 and 10 stay gaps. **Item template for 6948**: a live bag push is itself what queries each slot's template (`ui_items/feed.rs` calls `items.template(entry, …)` per slot), so a logged-in character always has it; the harness held a Hearthstone in bag 0 with no template behind it, which made `IsItemDataCachedByID` take the 600-tick poll arm that a ten-tick session start never finishes. **A zone**: `area.rs` pushes four host globals on every area change, and pfQuest's default `trackingmethod` 5 matches a quest's log header against `pfMap:GetCurrentZone()`, whose fallback is `GetRealZoneText()` (`map.lua:678`) — with no zone its tracker lists nothing however full the log is. Elwynn Forest, to agree with the seated log's header row. With all three in place the probe now walks the whole feature end to end: `localized=true`, `questlog=2`, `nodes=194`, `trackerrows=2 [The Fargodeep Mine, Kobold Candles]`. The survey table is unchanged by all of it |
| Quest-watch persistence (`Model::quest_log_watched`) | todo — **buildable, but the reference behaviour is the unconfirmed part, not the plumbing** | The set lives only in the VM (`script/model.rs:977`); nothing in `crates/` reads or writes it to disk, so a relog or `/reload` — which rebuilds the VM — drops every tracked quest. Two facts are settled and worth recording so the next pass does not re-derive them. **It is client-side**: `reference/1.12-message-catalog.tsv` has no quest-watch opcode at all, and `reference/1.12-shapes.tsv` lists `AddQuestWatch` (`0x4e1930`), `RemoveQuestWatch` (`0x4e1970`), `IsQuestWatched` (`0x4e1890`) and `GetNumQuestWatches` (`0x4e1860`) as engine globals on one vtable (`0x84b0f0`), so no server round trip is involved either way. **And the implementation is cheap and safe**, correcting an earlier worry: `quest_log_watched` is a `Vec<u32>` of **quest ids**, not log indices (`script/quest_log.rs`'s `watch_id_at` resolves the index to `QuestLogEntryView::quest_id` on the way in), so persisting it restores the right quests even when the log order changes — a `benilla-config/` file through `local_state.rs` plus a resolve once the log lands. What is **not** established is whether the reference 1.12 client persists the array at all: nothing in this tree says so either way (`AUTO_QUEST_WATCH` is the auto-track CVar's label, not the list), and the only claim to that effect was an investigation note with no source. Building it on that would be a silent fidelity deviation in whichever direction the guess went, which this file's own rule ranks below an absence. Not the pfQuest symptom in any case — that tracker's inclusion is not gated on watch state (`tracker.lua:524` uses `watched` for ordering and styling only) |
| `QUEST_TURNED_IN` | **built** | `quest.lua:261` registers it and `:310` uses `arg1` as the questID to stamp `pfQuest_history[arg1]`, the authoritative turn-in record that keeps the questlog REMOVE path from having to guess turn-in vs. abandon by name. Not a 1.12 event — `reference/1.12-events.tsv` has no row for it — so it is declared in `reference_ui.rs`'s `ALLOWED_BEYOND` with its reason, beside SuperWoW's `UNIT_CASTEVENT` and the `DEBUFF_*_OTHER` pair. **The earlier note here turned it down on the grounds that the questID was not available at the moment of the turn-in. That was wrong**: `SMSG_QUESTGIVER_QUEST_COMPLETE` carries `quest_id`, `xp` and `money`, `messages/quest/giver.rs` already parses all three, and `ui_quest/net.rs`'s `quest_complete` already had the struct in hand to build its chat lines — the fact was sitting unused one field away. Queued there (`QuestGiver::push_turned_in`, since a net handler has no VM) and drained in `feed_quest` before the snapshot's early-out, so it fires even though the reward click has already closed the panel. Measured cost of its absence: a quest already handed in kept its map and minimap markers. The old note claimed `pfQuest-octo`'s addon-message sync covered this; it does not — that sync **replaces** `pfQuest_history` wholesale with whatever arrives inside a 3-second window (`patchtable.lua:196-219`), so a slow or absent reply empties the history rather than filling it, which makes `/db query` a way to lose the record, not restore it |
| `ItemMixin:ContinueOnItemLoad` — the wait now **asks** | done — a one-line correction to a function already built | `compat/classic_api/item_mixin.rs`. Found while closing `HEARTHSTONE_ITEM_ID` above and worth its own row because it is a second, independent way for the same pfQuest feature to stay off. Upstream's `Item:CreateFromItemID(id) … :ContinueOnItemLoad(cb)` is how a caller *requests* an item's data — `RequestLoadItemDataByID` is the same namespace's bare spelling of the same act — and this port implemented only the waiting half: a `C_Timer` poll on `IsItemDataCached`, because 1.12 has no `GET_ITEM_INFO_RECEIVED` edge. But `C_Item.IsItemDataCachedByID` records no ask *on purpose* (its own registration says so: a caller polling "is it here yet?" should not trigger the query), so the poll only ever resolved for ids something else happened to read, and ran its full 600-tick bound to no effect otherwise. Concretely: a character whose Hearthstone sits in the bank has no bag slot reading template 6948, so nothing asks, so pfQuest's locale check never completes and the addon is off for that character even with the global present. The fix is one read through the `*ByID` family, whose shared `template()` helper puts a miss into `Model::item_stat_asks` for `ui_items/feed.rs` to drain — one source of truth for item data, unchanged, and no new plumbing. Once is enough: the app's pending set keeps an unresolved id across frames. The test drives the whole arm — ask recorded, nothing fired while the answer is absent, callback on the first tick after `set_item_template` — and fails on the first assertion with the line removed |
| `C_Map.GetAreas` — **this is why pfQuest drew map icons but no minimap icons** | done — one member, and it is the whole of the minimap half | `compat/classic_api/map.rs`, fed by `ui_world_map::seed_area_names` over the `AreaTableRes` the map catalog is already built from; supersedes the `GetAreas` half of the `C_Map.GetAreas`, `C_Map.GetAreaTriggerInfo` todo row above, which still stands for the trigger member. **The asymmetry was the whole clue and it is not in the minimap code at all** — pfQuest's two passes resolve the player's zone *differently*. `UpdateNodes` (world map) takes `GetMapZones()`'s name and, on a miss, `customids[GetMapInfo()]`, a table built at file scope from `C_Map.GetMapAreaIDs` (`map.lua:632-660`), which has shipped here since that member landed. `UpdateMinimap` has no such fallback: one line, `pfMap:GetMapIDByName(GetRealZoneText())` (`map.lua:1365`), over `pfDB.zones.revloc` — and this install's pfQuest has **deleted** its shipped name table (`db/<locale>/zones.lua` is a five-line stub saying the names now come from `C_Map.GetAreas`), so with the member absent `pfDB.zones.loc` was empty, `revloc` was nil, the name lookup answered nil, and the pin loop's own gate `if data[mapID] and minimap_sizes[mapID] …` (`map.lua:1383`) indexed by nil and skipped. **Silent by construction**: `data[nil]` is a legal read, so there is no raise, no log line and no missing-global the harness survey can rank — the name is only ever a table key here, the same blind spot `HEARTHSTONE_ITEM_ID` sat in. Measured with the read-back probe before and after (`--probe pfQuest --eval`): `pfDB.zones.loc` 0 entries → 1,480, `revloc` nil → built, and `pfMap:GetMapIDByName(GetRealZoneText())` nil → **12**, the same id the world-map pass already reached through `GetMapAreaIDs`, which is why the two passes now agree on the key pfQuest's node tables are built under. Two further silent losses close with it: `GetMapNameByID` (the browser's and the tracker's zone labels, `UNKNOWN` for every row) and `GetZoneIndex`, which walks the keys of `pfDB.zones.loc` as the zones to ask `C_Map.GetMapOverlays` for (`database.lua:1104`) — with no keys the subzone index was empty and `SearchZoneID` returned early for every subzone-placed objective. **The shape is pfQuest's own generator, not a guess**: `toolbox/extractor.lua:2084-2104` writes `pfDB["zones"][locale][id] = name` straight out of `SELECT * FROM AreaTable ORDER BY id ASC`, so the answer is the **whole** table (1,480 rows here, 1,400 of them subzone rows with no `WorldMapArea` map — the catalog keeps only the ~80 that have one) keyed by id, ascending. What it cannot fix, said plainly: the caller's reverse `name → id` index keeps the *first* id it meets for a name (`database.lua:285-287`) and 70 of the 1,480 names are carried by more than one row (`Westfall` by both 40 and 206, both top-level), so those names resolve by Lua's own table order. That ambiguity is the shipped table's too and nothing in the DBC says which row a name means; picking one here would be this file inventing a fact. **One correction rode along, and it was forced**: `GetMapOverlays`'s `tiles` array is now resolved on **first read** through a per-VM row metatable instead of being built eagerly (`overlay_row_meta`). A cell is measured by *decoding* its file (`benilla-assets::sprite_dimensions`), and until this member landed nothing ever walked every zone's overlays — `GetZoneIndex` now does, and it reads only `areaID` and the four `hitRect*`. Measured on this install: **1,019 tile files across 707 overlay rows, 1.5 s**, which eager tiles would have spent inside pfQuest's `OnUpdate` at the first quest search. pfUI's reveal is the only reader of `tiles` and is itself gated on `C.appearance.worldmap.mapreveal`, so a player with reveal off now pays none of it; a read of `overlay.tiles` answers the same array it always did and is cached on the row after the first. Also seated in the survey fixture (`addon_harness/mod.rs`), beside the race/class tables and the zone globals and for the same reason: an in-world session with an empty `AreaTable` is a state only the harness reaches, and without it the harness is blind to this whole fault class. Tests: `pfquests_minimap_gate_opens_on_the_zone_the_area_name_table_names` transcribes `database.lua:283-289`, `map.lua:583-595`, the `minimap_sizes` metatable and the `map.lua:1383` gate, and asserts the gate is **shut** on an empty table and open on a fed one; `the_whole_area_name_column_reaches_the_vm_including_the_unmapped_rows` fails a feed narrowed to mapped rows; `an_overlay_rows_tiles_are_measured_on_first_read_and_cached_after` counts probe calls and fails an eager build. **One interaction left standing, with the reason.** pfQuest-octo knows about the duplicate names and dedups them — `overwrites.lua:922-963` deletes 16 "phantom" ids whose names collide with a functional zone's, its own comment naming the exact mechanism ("GetMapIDByName scans the locale table with pairs() (non-deterministic order), so it may return a phantom ID instead of the functional one, causing quests and minimap nodes to not appear inside those dungeons"). That deletion lands on `pfDB.zones.<locale>-turtle`, which `patchtable.lua:92` merges into `pfDB.zones.<locale>` — and then `patchtable.lua:150` calls `pfDatabase:Reload()`, which **re-points** `pfDB.zones.loc` at this call's table and drops the merged copy entirely. So the dedup no longer applies, and those seven dungeon names resolve by table order again. Left alone on purpose: which id a name "means" there is a fact about *pfQuest's database* (which rows carry NPC and object references — the fork says so in as many words), not about `AreaTable.dbc`, and the client has no way to know it. It is also not a regression in either direction — an empty `loc` resolved **every** name to nil, so all seven were already dead — and the custom zones the deleted `-turtle` names existed to supply are in this install's own `AreaTable.dbc` anyway (Dragonmaw Retreat 5600/5601, Hateforge Quarry 5098/5103, Gilneas City, Frostmane Hollow, The Rock of Desolation), which is the whole reason the fork deleted its shipped tables for this call |
| 3D unit portraits on an addon's own `PlayerModel` pane (`CreateFrame("PlayerModel", …)` + `:SetUnit`) | todo — **genuinely not built, not a bug**; the 2D path beside it works | What pfUI asks for: `api/unitframes.lua:1455-1456` creates one pane per unit frame (`pfPortraitModel<label><id>`, plus an off-screen `next` pane for change detection) and its `OnUpdate` drives `:SetUnit(unit)` then `:SetCamera(0)` (`:1222-1226`), with `:SetModelScale`/`:SetPosition`/`:SetModel` on the not-visible leg (`:2030-2033`). Every one of those verbs exists and raises nothing (`script/modelframe.rs`; probed: the pane is a live `PlayerModel` named `pfPortraitModelplayer`, `SetUnit` + `SetCamera` return clean, and `GetModel()` stays nil after `SetUnit` as it does for every unit pane here). **What is missing is on the app side and it is a feature, not a line.** A `<Model>` pane with a `SetModel` *path* renders generically — `ui_models/mod.rs` says so in its own first line, "to an addon's `CreateFrame("Model")"` — but a pane with a *unit* is routed instead to a pre-built **booth**, and the routing key is the pane's **global name**: `portrait::MODEL_PANE_BOOTHS` is a seven-entry table of the stock files' own names (`CharacterModelFrame`, `TabardModel`, `PetModelFrame`, `InspectModelFrame`, `PetStableModel`, `DressUpModel`, `AuctionDressUpModel`) whose doc says "A pane not in this table draws nothing", and the extract's unit leg is literally `let Some(slot) = name.and_then(model_pane_booth) else { return; }` (`ui_script/extract/mod.rs`). An existing test already states the behaviour with an addon-shaped fixture: `a_named_model_pane_samples_its_booth_and_an_unclaimed_one_draws_nothing`. So the pane is created, sized, shown and asked for a unit, and the app draws nothing — which is exactly "the frame is there and empty", with no error anywhere. **What it would take**, named so the next pass can cost it: a *pooled dynamic booth*, keyed by the pane's `FrameHandle` rather than by a name. Each live unit pane needs a render layer, a camera, a dressed `StageRig` for the unit and a bake target of its own — the four things `portrait::sync_portraits` builds today for each of the nine fixed `SLOTS`, which it walks as a `const` array with a layer per slot off `PORTRAIT_LAYER_BASE` and a block of `const _: () = assert!(…)` keeping every booth layer distinct. The precedent for the pooled shape is in the same file: `UI_MODEL_CAM_LAYERS = 8` already caps how many *file* panes get a perspective camera at once ("a ninth draws nothing"), so a unit-pane block alongside it, capped the same way, is the shape — pfUI alone would want up to ~48 panes (player, target, targettarget, pet, party1-4, raid1-40) and only the shown ones need a booth. The framing is already settled and already written down: a `<PlayerModel>` renders through the model's raw `cameras[1]` frozen at load (`portrait/framing.rs::body_frame`, `0x505890`), lit by `BoothLight::pane` with no glow. **Not faked in the meantime**, and the tempting fake is worth naming: an unclaimed unit pane could be pointed at the round 64² bust bake that `SetPortraitTexture` already produces for the nine slots, and it would look plausible in pfUI's square portrait box — but a `<PlayerModel>` is a live model through a model camera, not a circular bust, and a caller cannot tell a stand-in from the thing. **The 2D path is not broken**, which is the other half of the answer: `SetPortraitTexture(region, unit)` works for all nine round slots (`extract/mod.rs`'s `portrait_unit` arm, honouring the `SetTexCoord` crop pfUI applies), so a player can have 2D portraits today by ticking pfUI's "Always Use 2D Portraits" (`C.unitframes.always2dportrait`). It is off by default — pfUI ships `always2dportrait = "0"` with `portraittexture = "1"` (`api/config.lua:224-225`), and that second flag is only the *fallback* leg, taken when `not UnitIsVisible(unit)` or `not UnitIsConnected(unit)` — so for a visible target the 3D leg is what pfUI asks for and what the empty box is. A raid or party slot past the nine has no round bake either, so the 2D fallback is itself blank there; that is the same fixed-`SLOTS` limit and would close with the same pooled booth |
| 3D unit portraits on an addon's own `PlayerModel` pane — **built**: a pooled dynamic booth keyed by the pane's `FrameHandle` | done — supersedes the `todo` row above, which costed it exactly right | **This is the empty 3D portrait box in pfUI.** The row above was correct in every particular: the pane was created, sized, shown and asked for a unit, and the app drew nothing because `portrait::MODEL_PANE_BOOTHS` routed a unit pane by the pane's *global name* and `pfPortraitModelplayer` is not one of the seven stock names. Built as that row specified. **The pool** (`portrait::UnitPaneBooths`): eight dynamic booths, each a `Booths` entry like any other — render layer (`UNIT_PANE_LAYER_BASE`, a new block on top of the `UI_MODEL_CAM_LAYER_BASE` ladder), camera, root and 256² target, all spawned at `setup_booths` because a camera spawned mid-frame misses the render world's extract. Keying by `FrameHandle` rather than by name is the whole point: `pfPortraitModelplayer` and an anonymous `CreateFrame("PlayerModel")` are the same kind of caller. **Claim and release** are the UI extract's, in `convert_entry`'s `ModelPane` arm through the new `BoothBridge::model_pane_slot`: the stock seven-entry table is tried first and unconditionally, so **no stock pane changed behaviour**, and only a pane outside it claims a pooled slot. The liveness sweep (`sweep_begin`/`sweep_end`) runs on the extract's **full-conversion** path alone, the one pass that sees every drawn pane — so `QuadContent::ModelPane` carrying a unit is now **unspliceable** (`splice_simple`), exactly as a `portrait_unit` texture already was, and for the same reason: an entry whose side channel decides which booth renders must be seen by the pass that rebuilds the whole map. **Only a pane the extract actually draws** can claim, which is what keeps pfUI's cost at one booth per unit frame rather than two: `api/unitframes.lua:1456` also creates a parentless, size-less `model.next` as a `SetUnit` change detector, and probing it in the harness gives `shown=1` but `GetLeft()==nil` — no resolved rect, so the extract's `let Some(r) = eq.rect else { return }` drops it and it never costs a slot. **Past the cap a pane draws nothing**, the same answer `UI_MODEL_CAM_LAYERS`'s ninth perspective file pane gets, and deliberately **not** the round 2D bust bake the `todo` row named as the tempting fake. A slot freed by a pane that stopped drawing reaches a pane the cap refused through one extra full conversion (`UnitPaneBooths::take_handover`), gated on a slot actually freeing so that nine permanently drawn panes cannot pin the full-conversion path on. **`SetCamera` is honoured, and it is the difference between a portrait and a full body.** A `<PlayerModel>`'s camera could not ride `ModelState::camera`, which resolves against the path-keyed `ModelFileFacts` a unit's model never enters, so `camera_pending` would never clear; the new `ModelState::unit_camera` is that slot. `SetUnit`'s load installs the model's raw index 1 (`0x505890`, the characterinfo camera the paper doll frames through) and `SetCamera` overwrites the same `+0x31c` slot — so pfUI's `SetUnit(unit)` then `SetCamera(0)` (`api/unitframes.lua:1223-1224`) ends on index 0, the model's **authored portrait camera**, a bust. `framing::pane_frame_at` picks `PortraitAnchors::camera` for 0 and `pane_camera` for 1; any other index falls to the fixed rig rather than to the other authored camera (the reference installs the NULL camera there and draws orthographic, which no `<PlayerModel>` here does). Through index 1 a 36×36 pfUI portrait box — the probed size of `pfPortraitModelplayer` — would hold a whole figure a few pixels tall. **`SetModelScale` and `SetPosition` are ignored**, exactly as the four stock body panes already ignore them, and the reason is the reference's own: an authored camera is published through the same scaled model root (`0x71439b` → `0x718960`), so both cancel — that is why `framing::pane_root_scale_at` returns 1.0 wherever the installed index names an authored camera. pfUI agrees in practice: it calls neither on the unit leg, only on the *file* leg (`:2030-2033`), which `ui_models` already serves. The unauthored-camera branch, where they would **not** cancel, is not built; see the `todo` row below. **Deviation, taken for cost (`PaneLife::Still`)**: the reference's `<PlayerModel>` is live, but it drew one in the main pass with no second view, where a unit frame's portrait is on screen for the whole session and there can be eight. A pooled booth bakes a **still**, frozen at Stand with no item emitters, re-baked on the same `SnapKey` edges the body panes re-snapshot on (`SnapKey` gained the camera index, so a `SetCamera` re-aims); between bakes `gate_booth_cameras` sleeps the camera and parks the rig, and the target keeps the last render. The four stock window panes keep `PaneLife::Live`. **Measured** (release, Ryzen 7 7800X3D / RX 7900 XTX, 2560×1440): steady state, 8 live panes cost **9.0 µs of CPU a frame** (1.13 µs a pane — one descendants walk and one `SnapKey` per pane, no render); one bake costs **7.7 µs of CPU** (33-draw look, teardown plus respawn, commands applied) plus **one 256² pass for the 4-frame settle window** — eight pool cameras forced active measure **+0.11 ms a frame** over the same build with the pool not spawned (5.548 → 5.660 ms mean of 3×500 frames), and they are active only during a settle. **Ambiguity cost: zero.** `portrait::sync_paperdoll`/`sync_inspect_booth`/`sync_petdoll_booth`/`sync_stable_booth` were four identical wrappers around one `sync_body_booth` call, each paying its own ~130 `Transform` pairs; they are now one `sync_body_booths` that drives the pool too, and `UPDATE_ACTIONABLE_CEILING` **fell 5,581 → 5,194**. `UnitPaneBooths` names only pairs `PortraitImages`/`BoothPanes` already made, and `net::GuidIndex` names none. Tests: `a_named_pane_keeps_its_window_booth_while_addon_panes_fill_the_pool_and_the_first_past_the_cap_draws_nothing` (replacing the row above's `a_named_model_pane_samples_its_booth_and_an_unclaimed_one_draws_nothing`), `a_hidden_unit_pane_frees_its_pooled_booth_for_the_pane_the_cap_refused`, `a_pane_frames_through_the_raw_camera_index_set_camera_installed`, `a_unit_panes_camera_is_set_cameras_index_over_set_units_default`, `a_unit_pane_extracts_the_guid_it_pinned_or_rereads_a_token_that_named_nothing`. Image evidence: `WOW_PORTRAIT_TEST` now bakes into `UNIT_PANE_SLOTS[0]` through camera 0 beside the paper doll's camera 1, so `WOW_BOOTH_DUMP=unitpane0:<png>:6` dumps the two side by side — a bust and a full body off one model |
| 3D unit portraits on an addon's own `PlayerModel` pane — **animated**: the pool spends a shared render *rate* | done — supersedes the `PaneLife::Still` deviation the row above took, which is now withdrawn | **The row above shipped them frozen and said so**; this closes that deviation. A `<PlayerModel>` is a live model (`0x76d680`) and the reference's never stopped moving, so a still is visibly the wrong thing in a unit frame. Every pane booth now bakes `BoothMotion::Loop` (`portrait::PaneLife::motion`, which no longer has a frozen arm) and the nine round portraits keep their still, because a round portrait *is* a still (`0x524f60`). **What the still was bought with, measured rather than assumed.** The cost of a live pane here is not the draw the reference paid: every pane is its own off-screen camera, and bevy's `check_visibility` sweeps the whole visible population once per *active* view before the render world extracts, queues and encodes a pass for it. Measured at 256² against the `ui-unitframes` capture's 14.9 k-entity outdoor scene (release, Ryzen 7 7800X3D / RX 7900 XTX, `WOW_FPS_PROBE=3000` + `WOW_FPS_JOURNAL`, nine content booth cameras forced active against the same build with none): **+38 µs of GPU, ~0.4 ms of process CPU across all threads, ~60-90 µs of main-thread CPU and ~0.1 ms of wall frame time, per camera-frame**. The GPU figure is tight (0.570 → 0.910 ms, every repetition); the CPU figures scatter ±25-50 % run to run. Eight of those every frame — what `PaneLife::Live` for the pool would mean — is **~0.8 ms of frame time and ~3.2 ms of process CPU a frame at any frame rate**, and it grows with the frame rate, which is the wrong direction for a 36-point portrait box. **So the pool spends a rate, not a camera per pane per frame** (`PaneLife::Paced`): `boothPaneRate`, benilla's own CVar, is **60 pane renders a second shared between the panes actually drawn** — one portrait up animates at 60 Hz, the usual player+target pair at 30 Hz each, four at 15, the full eight at 7.5, and a pane can never render faster than the client draws frames. The whole feature therefore costs the same at 20 fps as at 300 and the same with one portrait up as with eight: **2.3 ms of GPU, ~24 ms of process CPU and ~4.5 ms of main-thread CPU a second**, which at 144 fps is **+0.016 ms GPU, +0.17 ms process CPU and +31 µs of main thread a frame** — about a twentieth of what full-rate live would have cost there. `boothPaneRate 0` freezes the pool back to the still. **Between renders the camera sleeps and the rig parks**, and that is what makes a coarse cadence look like animation rather than slow motion: `AnimParked` holds the *pose* while the sequence clock keeps running (`benilla_world::rig_anim`, whose `parked_rig_freezes_bones_only` is exactly this property), so each wake lands on the pose the absolute clock says. The clip plays at the rate the artist authored; only the sampling is coarse. The park and the wake are the same edge `gate_booth_cameras` already drove, so no second system and no new resource: **ambiguity cost zero**, `UPDATE_ACTIONABLE_CEILING` unmoved at 5,194. **The eight ticks are staggered** by each drawn pane's rank in the cadence (`portrait::pool_pace_phases`) — rank and not slot index, because the period shrinks with the pane count, so a fixed eighth-of-a-period offset would land three panes' renders inside one frame and idle the next five. Above the budget's own rate no frame ever wakes more than one booth camera. **Item emitters stay off a paced pane** (only `PaneLife::Live` spawns them): a booth that renders one frame at a time has its emitters frozen in between, so a weapon glow would crawl instead of running, and through the camera-0 bust a unit frame asks for it is out of frame anyway. The four stock window panes keep `PaneLife::Live` with their emitters. Tests: `eight_pooled_portraits_spend_the_same_render_budget_as_one_at_any_frame_rate` (the budget, the even split and the stagger, over 20/60/144/300 fps × 1-8 panes), `a_pooled_unit_pane_animates_at_the_pools_rate_where_a_window_pane_runs_live` (the policy: pooled ⇒ paced ⇒ looping and emitter-less; stock ⇒ live), `a_zero_pane_rate_freezes_the_pool_instead_of_running_it_slowly`, `a_stalled_frame_owes_the_pool_one_render_and_not_the_whole_backlog` (phase-locked, so a hitch is not paid back as a burst), and `cvars::tests::registered_defaults_mirror_the_code_truths` welds `boothPaneRate`'s registered 60 to `PaneRate::default()`. Image evidence: `WOW_PORTRAIT_TEST` now bakes its two *pane* slots looping, as both are live panes in production, so `WOW_BOOTH_DUMP=unitpane0:<png>:<secs>` at 6 s and at 12 s are two different poses of the same model (MAE 34.6 over the 256² target, 54 % of pixels moved) where before they were identical |
| A unit pane's `SetModelScale`/`SetPosition` on a display with **fewer than two cameras** | todo — the branch where the factors do not cancel | Named by the row above rather than guessed at. Where the installed camera index names an authored camera the reference publishes it through the same scaled root (`0x718960`), so `SetModelScale` and `SetPosition` cancel and ignoring them is exact. Where it does not — a display with no `cameras[1]`, or any index past the file's table — the fixed pane rig (`0x7ac930`) sits *outside* the model and would see both; `framing::pane_root_scale_at` already applies `pane_model_scale(display_aspect)` there, and the two Lua factors would multiply into it. Not built because nothing in the bundle exercises it: pfUI calls neither verb on the unit leg (only on the file leg, `api/unitframes.lua:2030-2033`, which `ui_models` serves), the four stock body panes call neither, and `SetPosition`'s unit ladder for a booth (`0x76d1a0`'s `pos · layoutScale`, in model units) is only written down for the *ortho* leg — adopting it for a perspective booth with no caller to check against would be a guess that looks like a feature. The place is `framing::pane_root_scale_at` plus a root translation in `sync_body_booth`'s pose block |
| `GetPlayerGuid()` / `IsPlayerGuid(guid)` | done | `compat/classic_api/unit.rs`, beside `UnitGUID`, off the same `Model::unit("player")` read so the three cannot disagree. **Not DLL exports**: ClassicAPI ships them as two lines of its own embedded Lua, which `strings ClassicAPI.dll` quotes verbatim — `function GetPlayerGuid() return UnitGUID("player") end` and `function IsPlayerGuid(guid) return guid == GetPlayerGuid() end`. Built in Rust rather than as a Lua chunk, since `benilla-ui` holds no persistent Lua `Function` handles (`LUAI_MAXCSTACK`). **Found by firing nampower's aura events into pfUI**: every handler of `AURA_CAST_ON_*` and `DEBUFF_*_OTHER` in this install calls one of them *unguarded* on the line it needs a caster — `libs/libdebuff.lua:1143`, `:1256`, `:1407` and `modules/innervatecall.lua:66` — so with these nil each event raised a Lua error and the handler's whole body was skipped. A dead feature made noisy instead of working is the same mistake in the other direction; the discrimination test for this renames `GetPlayerGuid` and watches the debuff-event transcription go silent. A unit *token* answers false from `IsPlayerGuid`, as upstream's `==` against a GUID string does |
| `GetInventoryItemRepairCost` (restated) — **built; the earlier decline rested on a false premise** | done | The row above declined it because "1.12 computes repair cost **server-side only** and the client never receives or derives a per-item figure". That is wrong twice over, and the second refutation is in the reference itself. (1) This tree already had the arithmetic: `ui_merchant::item_repair_cost` is the reference's `0x4faf30` over `benilla_formats::DurabilityTables` (`DurabilityCosts.dbc` × `DurabilityQuality.dbc`), and `repair_all_cost` already summed it across the equipped slots and the bags for `GetRepairAllCost`. (2) **`GameTooltip:SetInventoryItem(unit, slot)` returns the per-item repair cost as its third value in stock 1.12** (`0x532ee0`), and stock `PaperDollFrame.lua` prints the "Repair Cost" line off that return under `InRepairMode()` — no packet is involved at any point. What 1.12 lacks is only a *slot-keyed getter*; the figure itself was always client-side, and benilla's own third return had been hard-wired to 0 on the same mistaken belief (now live, so that stock line works too). Upstream confirms the shape and the one-helper design: ClassicAPI's `src/item/RepairCost.cpp` says in as many words "Matches the third return value of `GameTooltip:SetInventoryItem`", and the same helper backs `C_Container.GetContainerItemRepairCost` and the engine's `RepairAllCost` (`0x4fbd60`). **Shape:** one number, always — `0` for an empty slot, an item with no durability, a fully repaired one, or anything neither weapon nor armor, because upstream forwards 0 "because the caller asked 'what's the repair cost' and 0 is a meaningful answer". Deliberately *not* `GetInventoryItemDurability`'s three-case discipline: that one answers **nothing** for an empty slot because its callers branch on `if cur and max then`, where this one's callers *sum* (`pfUI/modules/panel.lua:417` adds `(GetInventoryItemRepairCost(id) or 0)` across the band). A non-number raises the usage error upstream raises; a slot below 1 answers 0. **Feed:** a new `InvSlotView::repair_cost`, computed in `ui_char.rs`'s `slot_view` by calling `item_repair_cost` itself rather than copying the arithmetic — a quote that disagreed with the vendor's bill would be a bug no caller could detect. **Cost:** nothing per frame. `feed_char` is edge-gated and a slot's cost can only move when its item, its template or the discount does; measured at **+2.0 µs per gate opening** in the worst case (12.9 µs vs 10.8 µs for a whole `feed_char` with all 19 slots worn and damaged, release). Outside the gate the only new work is the discount, which short-circuits on `MerchantOpen::vendor` being `None`. **Ambiguity: zero** — the one new pair (`feed_char` ↔ `close_npc_session_out_of_range<MerchantOpen>` on `MerchantOpen`) is declared away with `.after`, which is also the right order: walking out of a vendor's range must put the list price back in the frame the window shuts. **Discount:** the fed number carries the open merchant's price discount (`0x4faf8a`) and the full list price with none open — not a fallback but `0x4faf30`'s own behaviour, which takes a discount only once it resolves the merchant guid, and which upstream states for this very function ("outside a vendor interaction the engine short-circuits the discount path and we get the raw base cost"). So pfUI's panel tooltip, read away from a vendor, quotes the full price; read at a repair vendor the player is Honored with, it quotes the 10% less that vendor will actually charge, and the merchant window's own rows and `GetRepairAllCost` move with it because all three are this one number. The player is never under-quoted — a discount only ever takes money off — and the figure never disagrees with the bill. Not built alongside: `C_Container.GetContainerItemRepairCost`, which is now unblocked for the same reason and needs only the same field on `ContainerSlot` (it would feed `GameTooltip:SetBagItem`'s third return too, still 0) |
| `IconDataProviderMixin` + `IconDataProviderExtraType` + `IconDataProviderIconType` + the four `Get*MacroIcons` mutators + `CreateAndInitFromMixin` (restated twice as todo) — **built; the enumeration was reachable and cheap, and the enum values were readable** | done | The two rows above were right that the constant alone fixes nothing and wrong on both blockers behind it. **Blocker 1, "the mixin needs an icon catalog this VM has no feed for at all":** it has had one all along — `Model::macro_icons`, loaded once per VM by `ui_macro::load_icon_catalog` from `benilla_formats::load_macro_icons`, which walks the chain's `(listfile)` union. **Measured on this install:** the walk is 102,144 names in **471 ms** (release) and is *already paid* for 1.12's own `GetNumMacroIcons` chooser; classifying all three lists out of it is **1.4 ms**. The only half that was missing is the `INV_*` item bucket 1.12's `BuildMacroIconList` filter throws away — **2,384** entries against **670** spell ones, about **100 KB** resident and **~1 ms** of already-done I/O, in the same single walk (`load_macro_icon_catalog`). A picker therefore shows **3,054** icons on this install (1 question mark + 669 spell + 2,384 item), verified end to end against the real catalog: constructing the provider is **447 µs**. **One real cost had to be fixed, and it is upstream's own shape, not ours.** pfUI's search box re-walks the whole catalog per keystroke, calling `GetNumIcons` *and* `GetIconByIndex` per icon, and the mixin calls `table.getn` on both buckets inside each — where 1.12's `table.getn` is `luaL_getn` (`0x6f5050`, faithfully reimplemented in `lua50/table_size.rs`), which **counts `rawgeti` from 1 to the first nil** when no size is remembered. Measured: **95 µs** per `getn` on the 2,384-entry bucket, so a keystroke cost **315 ms** — about eight frames. The four mutators now record 5.0's remembered size with `table.setn` after appending, which is what 5.0's own `table.insert` does on every append and what `luaL_setn` exists for, so `getn` takes its first branch: the same keystroke is **3.0 ms**, a 103× drop, with the mixin's body unchanged and nothing visible added to the caller's table (the size goes to 5.0's weak registry store). `each_enumeration_records_the_remembered_size_so_getn_is_not_a_walk` pins it as a mechanism, not a duration — a stored size wins over the walk, so blanking the last slot must not change `getn`. **Blocker 2, "the values cannot be taken from the one call site":** true of the call site, but upstream publishes the file — ClassicAPI ships `IconDataProviderMixin` as *addon Lua*, `AddOns/!!!ClassicAPI/Util/IconDataProvider.lua`, whose own comment states `EnumUtil.MakeEnum("Spell", "Item")` is `{ Spell = 1, Item = 2 }` and which spells `IconDataProviderExtraType` as `{ Spellbook = 1, Equipment = 2, None = 3 }`. **Blocker 3, the `loose`/`mpq` axis** `macro_ext.rs` called unanswerable: answered rather than dodged. benilla reads only the archive chain and has no loose-file icon scan anywhere, so `loose` is empty **by construction**, not by under-reporting — and the one consumer cannot tell either way, because the mixin calls all four and concatenates (upstream's own note records that its tags were once inverted and nobody noticed for exactly that reason). All of it lives in `compat/classic_api/macro_icons.rs`: the four mutators in Rust over two new `Model` buckets, and the mixin as a Lua chunk over the existing `CreateFromMixins`, as `item_location.rs`, `item_mixin.rs` and `pools.rs` already do. **Shape, which a test caught:** bucket entries are **uppercase basenames** with no `Interface\Icons\` prefix and no extension (`"INV_SWORD_25"`), because the mixin concatenates `INTERFACE\ICONS\` itself — deliberately *not* 1.12's `GetMacroIconInfo` shape, which is the full path. And the bucket key strips at the **first** dot (upstream's `NormalizeIconKey`) where 1.12's chooser strips at the last: the first pass of this work got that wrong and `Ability_Druid_Mangle.tga.blp` came out as `ABILITY_DRUID_MANGLE.TGA`, which `the_icon_picker_buckets_are_bare_uppercase_stems_that_all_resolve` failed on. That test also checks every entry resolves through `benilla_assets::sprite_candidates`, so no grid cell draws as a white square. **Two deliberate deviations**, both documented in the file: the question-mark seed upstream hooks into 1.12's *engine* list is not copied (1.12's own `BuildMacroIconList` does not have it, and the mixin puts the question mark at index 1 itself), and the `Equipment` extras are the **worn** items via `GetInventoryItemTexture("player", slot)` — which is what upstream's own file header describes the type as — rather than upstream's broader `GetInventoryItemsForSlot` walk, which needs an `InventoryType`→slot mask, the `SMSG_SET_PROFICIENCY` table benilla does not track and packed `ItemLocation` keys. The extras are a deduped seed prepended to the full list, so the narrower set costs a caller nothing it cannot reach by scrolling, where the alternative was the Equipment branch raising on a nil global — the half-feature this row was declined twice to avoid. **Cosmetic gap, not built:** `CreateIconPicker` labels its filter dropdown with `ICON_FILTER_ALL`/`ICON_FILTER_SPELL`/`ICON_FILTER_ITEM` and `ICON_SELECTION_TITLE_CURRENT`, later-client GlobalStrings nothing here defines; they read nil, so those three labels draw blank and nothing raises. Inventing English for them is a GlobalStrings question, not this one |

## The 5.1 syntax backport — the half that was assumed free and was not

The row above used to read *"free — benilla's VM is mlua/Lua 5.1 already"*. It was wrong, and it
cost a whole addon suite.

benilla does build on Lua 5.1.5, but `third_party/lua-src` is a **fork that deliberately 5.0-ifies
the grammar**, because stock 1.12 is Lua 5.0 and the corpus is 5.0 code. Three arms were deleted
from `lparser.c` (`simpleexp`'s `case TK_DOTS`, `getunopr`'s `case '#'`, `getbinopr`'s `case '%'`)
and `read_numeral` was replaced with 5.0's, which has no hex. Every one of those deletions is
byte-read out of the client's own parser and every one was correct **about stock 1.12**.

No OctoWoW client runs stock 1.12. `ClassicAPI.dll` is in the realm's bundle and rewrites every
chunk at the `luaL_loadbuffer` chokepoint — file scripts, `loadstring` and XML `OnLoad` alike —
adding exactly five constructs: `#`, `%`, `...` as an expression, `0x` hex literals and `[=[ ]=]`
leveled long brackets. The realm's addons are written against *that* grammar.

The bill came in with **SoftSpoken** (`z1xel/SoftSpoken`, a 1.12 narration port whose only stated
dependency is ClassicAPI). Nine files across six addons failed to compile at all:

| file | line | construct |
|---|---|---|
| `SoftSpoken/SoundQueue.lua` | 440 | `#SoundQueue.sounds` |
| `SoftSpoken/Transcript.lua` | 100 | `0x3040` |
| `SoftSpoken_Stories/VoiceOver.lua` | 882 | `#` |
| `SoftSpoken_Stories/Compendium/QuestCatalog_112.lua` | 24 | `%` |
| `SoftSpoken_Stories/Compendium/QuestPage_112.lua` | 21 | `function API(f,...)` |
| `SoftSpoken_Writings/Checksum.lua` | 35 | `%` |
| `SpokenZonesAudio/Data/Sounds.lua` | 9 | `local ADDON_NAME = ...` |
| `SpokenBooksAudio/Data/Sounds.lua` | 12 | `local ADDON_NAME = ...` |

A syntax error takes the whole chunk, so each one also left every global it defines undefined, and
`SoftSpoken/Sources.lua`, `UI/Actions.lua` and `UI/PlayerFrame.lua` then raised at runtime indexing
the namespaces that were never built.

**What was done** (`third_party/lua-src/BENILLA.md` carries the hunk-by-hunk detail):

- The three deleted parser arms are restored, as stock 5.1 writes them.
- `read_numeral` grew an explicit `0x` arm. It could not simply take 5.1's version back: 5.1
  reached hex through a trailing `while (isalnum(c) || c == '_')` slurp, and that slurp is what has
  to stay gone — it would also swallow the word glued to a numeral's tail, costing `1then`
  (`AdvancedTradeSkillWindow2.lua:3878`), which the client's own lexer compiles. The prefix arm
  gives both.
- Addon file chunks are now **called with `(addonName, addonPrivateTable)`**, the pair modern
  addons read out of `...`. Taking the construct without passing the arguments only moves the
  failure from compile time to the next line, which is the same thing ClassicAPI's own notes
  record (`UiScript::run_addon_chunk`).
- `[=[ ]=]` leveled long brackets were already stock 5.1 behaviour and needed nothing.

**What it costs, and the two addons that pay it.** 170 corpus `loadstring` sites ask which
interpreter they are on with `loadstring("return function(...) return ... end")`, and 92 library
files in 24 folders branch on the answer. They now take the 5.1 branch — as they do on a real
OctoWoW client. Two branch *wrongly* there, and ClassicAPI ships a compensation for each; benilla
now carries the same two in `script/compat/classic_api/lua51_probe_fallout.rs`:

- **Compost-2.0 rev 17406+** (bundled by BigWigs, QuickHeal and others) replaces `lib:Erase(t)`
  with `function lib:Erase() return {} end`. The stub takes no parameter, so every caller that
  clears in place silently stops clearing. Probed by behaviour, not by revision, and re-checked on
  every `ADDON_LOADED` because AceLibrary can upgrade a library mid-session.
- **Cartographer_Notes** hooks `WorldMapDeathRelease`, a frame 1.12's WorldMap never had, once it
  believes it is on a modern client. An inert hidden stub restores vanilla's outcome.

1.12's own dialect is untouched by all of this: `LUA_COMPAT_VARARG` withholds the `arg` table only
from a function that actually *uses* `...` as a value, so the shipped FrameXML's
`function f(...) … arg.n … end` still gets `arg`, and the two dialects coexist one function at a
time.

## VanillaUtils.dll — inferred (bespoke OctoWoW build), lineage now partly confirmed

| Area | Status | Notes |
|---|---|---|
| `vanilla1121_*` function family | inferred, upgraded | `Vanilla1121_functions.cpp`/`.h` is a REAL file in the open-source `MarcelineVQ/UnitXP_SP3` repo — `vanilla1121_getVisiableObject`, `vanilla1121_inCombat` and others really exist there under those exact names, not a VanillaUtils-only invention. But in that repo they're native C++ helpers the hook calls internally (no `lua_register`/`luaL_Reg` for them found in its `dllmain.cpp`), not confirmed as Lua-callable globals there. This install's own export table showed a Lua-registration wrapper set (`lua_pushnumber`/`luaL_openlib`, …) alongside these names, which is still the best evidence they *are* exposed to Lua on this specific build — a different/extended fork from the mirror checked. Net: the names and rough purpose are now confirmed real; whether they're Lua globals here, and their exact argument order, are not |
| `UnitGUID(name)` | todo, inferred | directly exported in the mirror too, name→GUID; behaviour (what "name" matches — a currently-visible unit, a roster entry, something else) still unconfirmed |

## VanillaHelpers.dll (this build) — inferred (differs from upstream `isfir/VanillaHelpers`)

| Area | Status | Notes |
|---|---|---|
| `SetUnitBlip(unit[, texture[, scale]])` | done | `compat/vanilla_helpers.rs` queues a `BlipOverrideRequest` keyed by the unit's resolved GUID (so SuperWoW's raw-GUID and `markN` tokens work here too); `minimap::blips::drain_blip_overrides` folds it into the `BlipOverrides` resource, loading the named texture once through `minimap::blip_texture_path` (FrameXML-style `Interface\…` spelling → an `mpq://…blp` asset path); `emit_party_dots` draws the override's whole texture at its own scale instead of the party atlas cell. A one-argument call clears the override. 1.12 has no generic per-unit minimap blip at all — only party members, tracked/quest dots and landmarks — so party dots are the only unit blip there is to retarget |
| `SetObjectTypeBlip(type[, texture[, scale]])` | partial | the Lua side is built and queues an `ObjectType(u32)` override keyed by `AreaPOI` icon id (the only per-landmark key this client carries), and the override map stores it — but `emit_landmarks` does not read it yet, so the call is currently inert. What "type" actually indexes in the real DLL is unpublished (plausibly its own landmark-category enum, not `AreaPOI.icon`); wiring the draw site to a key whose meaning is a guess would make a wrong override silently paint the wrong landmarks, so the read is deliberately left for a pass that can check it against the real mod |

## Minimalist-AutoLogin-Plus (`Stormhand-dev/Minimalist-AutoLogin-Plus`) — a GlueXML addon, rebuilt natively

Not a DLL, and the reason it is in this document at all is the same as theirs: **it cannot be
installed.** It is Lua under `Interface\GlueXML\`, and this client runs no glue Lua. The login,
character-select and character-create screens are Rust (`login/`, `char_select/`, `char_create/`);
the only glue files read are read as *data*, not script (`glue_strings.rs` text-parses
`GlueStrings.lua`, `challenges.rs` text-parses `ChallengeList.lua`). There is no glue VM, no
`GlueXML.toc` loader and no glue widget surface to build frames against, so dropping the mod's
files into `Data/Interface/GlueXML/` leaves them inert — nothing opens them. Its behaviour is
rebuilt in `autologin.rs` instead.

| Area | Status | Notes |
|---|---|---|
| Remember the password | done | `autologin.rs` holds the store; `login::enter_login` fills both boxes when the screen comes up. **Fill only — deliberately not automatic.** The mod submits the form and enters the world for you; both halves of that were built here and then cut on the player's own call. An auto-login that lands you in the world is a client you cannot get a screen out of without knowing a trick, and the saving over a filled box is one click. The fill is gated on the tick as well as on the stored text, so unticking stops it in the same frame rather than waiting on the secret being cleared |
| Credential storage | **superseded: encrypted** | `benilla-config/autologin.toml`, written `0600` by `local_state::write_atomic_private` (asserted, including that it tightens a file that was already world-readable). Plaintext is the mod's own behaviour and its README's own warning; `0600` protects it from other users on the machine and from nothing else — anything running as this user can read it, and it lands in any backup of the folder. Its own file rather than a key in `config.toml`, because that is the file a player pastes into a bug report. Written **on the roster**, not at submit: a roster is the proof the credential was accepted, so a typo is never persisted and refilled on every later launch. Unticking the box **clears the password**, since that is the only way to get it off disk from inside the game. **Superseded at the player's explicit request:** the box now writes `password_encrypted`, the authenticated blob of `crate::credential`, through `AutoLogin::remember`; `migrate_plaintext` upgrades an existing plaintext file in place on the next launch, and `effective_password` still reads the old field so a file written by an older build logs in once before it is upgraded. What changed is the file; what did not is the threat model — see the credential section below for what the blob answers and what it cannot |
| Remember the last character | done, **selects only** | `char_select::apply_roster_policy`. The roster is always shown — nothing enters the world for the player. Remembered by **name**, and it outranks 1.12's own `lastCharacter` CVar, which is not a preference but a correctness fix: that CVar is a row *index*, and this screen now lets the player reorder rows, so after a reorder the index names whoever moved into that slot. A name survives reordering; an index does not. A remembered character who is gone (deleted, or another realm) falls back to the stock row. Recorded in `select_input` — the path that means *the player chose* — so a reconnect's re-pick and the env fast paths cannot rewrite it |
| Login screen cleanup | done | `cleanLoginScreen` (CVar, default **1**) drops the Blizzard logo, the `BLIZZ_DISCLAIMER` line and the version string. That is the whole of what this screen had left to hide: the rest of the mod's list — the Turtle website/armory/forum/Discord/Reddit buttons, Credits, Cinematics, Terms of Use, ESRB, Manage Account, Community Site, server news — **this screen never drew**, because `login/` keeps only what logging in needs (its module doc says so, and predates this work). Read once in `enter_login` and latched on `LoginForm`, not read per frame where it is used: the latter measured at six undeclared orders against every writer of the registry, for a value that cannot change while the screen is up (there is no console at the login screen to write it from) |
| Character row reordering | done | The mod's per-realm `order` + `char_buttons_locked`. `autologin::apply_order` is a permutation by construction: saved names first in their saved order, anything unmentioned keeping its server order on the end, so a character created since the order was saved appears at the bottom rather than vanishing and one deleted elsewhere is skipped rather than leaving a hole. Applied in `apply_roster_policy` *before* anything indexes a row, because the remembered-row CVar, `select_created_by_name` and `WOW_CHARSELECT_PICK` all mean rows as the player sees them. The arrows fold into `refresh_list`'s existing row loop (they are `Button`s carrying a `SelectAction`, so that query already walked past them) rather than a second `Visibility` writer. A move keeps the selection on the *character*, not the row — swapping rows under a highlighted name would silently re-aim Enter World at its neighbour |
| The button's label | deviation | The mod labels it `Unlock Characters` always and greys the caption while unlocked. Here it is **`Reorder Characters`**: a greyed caption is this screen's own word for *disabled* (`glue_hilights` greys exactly that way), and a fixed label is wrong in one of its two states. Naming the mode is accurate in both and needs no retitling — which would mean rewriting the caption's outline copies too. The arrows appearing on the rows are the state readout |
| Multi-account manager | not built | The account button column, per-account labels, autocomplete-by-letter on the username field, add/remove/reorder of accounts, and the per-account character memory that goes with them. One account is what the store holds; the rest is a second screen's worth of UI. Scoped out deliberately, not blocked |
| The mod's own persistence | n/a | It stores through SuperWoW's `ImportFile`/`ExportFile`, which are themselves unbuilt here (the SuperWoW "new functions" row above). This writes its own file instead, so the dependency never arises |


## pfUI-for-ClassicAPI — the measured gap, and what of it actually fires

This pfUI build is written **against ClassicAPI**, so "1.12 does not have it" is not by itself a
reason to decline a function: the realm ships that DLL and the addon is entitled to the surface.
Three earlier declines were wrong on exactly that ground and are now built (`UnitSpellHaste`,
`Item:CreateFromItemLink`, `C_ChatBubbles`).

**Method.** Every `C_<Namespace>.<Member>` and bare `Upper(` call across the installed AddOns
(1,784 candidates) was extracted statically and then resolved against a **loaded** VM — so what is
left is what an addon can actually reach and find missing, not what a grep imagines. 37 of the
misses are `C_*`, and **all 37 are in ClassicAPI's own surface** (`docs/classic-api-functions.md`;
`C_EncodingUtil` spells its pair `EncodeBase`/`DecodeBase`, which is why a naive match drops it).

**Reachability is the thing that matters, and most of the 37 are unreachable.** pfQuest guards
every one of its ClassicAPI calls (`if not (C_TaxiMap and C_TaxiMap.GetTaxiNodesForMap) then`,
and likewise for `C_SpellBook.GetSkillLineRank`, `C_Map.GetAreaTriggerInfo`,
`C_Item.RequestLoadItemDataByID`). Two whole pfUI modules gate themselves off at load and so can
never reach the members they would otherwise call: `equipmentmanager` returns at its first line on
`if not C_EquipmentSet`, and `loothistory` only runs `FullUpdate` while its frame is shown, which
needs `LOOT_HISTORY_FULL_UPDATE`/`ROLL_CHANGED`/`ROLL_COMPLETE` — three events this client does not
fire. **A note in an earlier revision of this file claimed `Item:CreateFromItemLink` "will raise on
a loot roll"; it does not, because that module never runs.** The call path was never checked.

| Area | Status | Notes |
|---|---|---|
| `C_ChatBubbles.GetAllChatBubbles` | **done, the live bubbles** | The one genuinely hot absence the sweep found, and reproducible: `pfUI.bubbles:ScanBubbles()` raised `attempt to index global 'C_ChatBubbles'`, and pfUI runs it the frame after **every** `CHAT_MSG_SAY`/`YELL`/`MONSTER_SAY`/`MONSTER_YELL` within earshot. It answered an *empty list* for a round — truthful, because bubbles were overlay quads with no Lua frame to hand over — and that row said making them addressable was "the real fix and is not built". It is built: `benilla-ui`'s `script/chat_bubble.rs` is a pool of real frames and this answers them in pool order, live ones only, a fresh table per call. The order is stable for a bubble's whole life, which is what an addon keying a cache on the frame needs, and is deliberately **not** the stacking order, which changes every frame with the camera. pfUI's own loop over it is transcribed as a test |
| `C_Spell.GetSpellDispelType` | done | The other hot one: `libs/libdebuff.lua:379` calls it once per debuff while walking aura slots 33-48, so it runs for every debuff on every scanned unit — continuously, in combat, which is when the debuff display matters. Backed by widening [`SpellLookup`] with `Spell.dbc`'s `Dispel` column, the route this file already named for the `C_Spell` predicates; `SpellDisplay` carried it already, so nothing new had to be parsed. Answers the **raw id**, not `SpellDispelType.dbc`'s localized name, because the caller keys its own `dispelTypeMap` on the number and a name would make a localized realm answer something that table cannot match. `0` ("no dispel class") answers **nil**, which the call site's `if dispelId and dispelId > 0` already reads the same way. The book arm takes it from the probe alongside `reagents` — a spellbook slot carries neither column |
| `Item:CreateFromItemLink` | done | Keyed on the id inside the link, which is the same object here: every `ItemMixin` getter reads a `C_Item.*ByID`, and a 1.12 link carries nothing per-item beyond the id — no bonus ids, no modifiers, no scaling — so the link and id forms cannot disagree about anything the mixin exposes. A link naming no item (nil, a spell or quest link, a malformed string) yields an **empty** item rather than raising, which is what the call site's own `if item and not item:IsItemEmpty()` expects. Built for correctness, not for a live error: its only caller is the loot-history module, which never runs |
| `UnitSpellHaste` | done, **0** | 0 is the *answer*, not a stub: 1.12 has no haste stat anywhere — not a `UNIT_FIELD`, not an item mod, not a spell modifier — so every unit genuinely has 0% spell haste and the real DLL has nothing else to read either. pfUI's player module calls it unguarded into a `string.format("%.1f%%")` (`modules/player.lua:87`) whenever its haste readout is on, so the absence raised once per 0.25s tick and took the neighbouring "+N SP" line down with it |
| `C_EquipmentSet` (13 members) | not built, **unreachable** | 1.12 has no equipment sets at all. pfUI's manager is a backport of the 4.3.4 `GearManagerDialog` and gates itself off at its first line (`if not C_EquipmentSet or not C_EquipmentSet.CanUseEquipmentSets() then return end`), so the module never loads and none of the 13 is ever called — verified in a loaded VM (`pfUI.equipmentmanager` is nil). Building the read half to answer "no sets" would load a manager that can only ever show an empty list; building the write half means a persisted set store and an equip sequencer, which is a feature, not a compat shim |
| `C_LootHistory` (4 members) | not built, **unreachable** | Needs the three `LOOT_HISTORY_*` events as well as the namespace — the module's `FullUpdate` returns unless its frame is shown, and only those events show it. The data is on the wire and already parsed (`LootStartRoll`/`LootRoll`/`LootRollWon` carry the roll key, the roller, the dice value, the vote and the winner), so a real history is buildable: accumulate per `(looted_target, item_slot)`, resolve roller GUIDs to name/class, fire the three events. A feature worth doing on its own, not an error to patch |
| `C_TaxiMap.GetTaxiNodesForMap` — **the flight-master layer** | done | `compat/classic_api/taxi_map.rs` over a new feed, `ui_taxi/map_nodes.rs`; supersedes this member in the "not built" row below, which stands for the rest of its list. The guard that row cites is exactly why it mattered: pfQuest *is* guarded, so the absence produced no error at all — `pfDatabase:SearchFlightNodes` returned an empty table, the user's "flight masters" option stayed ticked, and nothing was ever drawn. Same silent-by-construction shape as `C_Map.GetAreas` above, and the same consumer. This install's pfQuest has **deleted** its shipped `pfDB.meta.flight` table for this call (`db/meta.lua:181` is a stub whose comment says the data "always comes live from the client (ClassicAPI)"), so there is no fallback behind it. **The contract is half read off the DLL and half off the caller**, and the file says which is which: `C_TaxiMap`, `GetTaxiNodesForMap`, `nodeID`, `faction`, `reachable`, `state` and the `FlightPathFaction`/`FlightPathState` enum names are all in the bundled `ClassicAPI.dll`'s string pool; the `areaID`/`mapX`/`mapY` triple is **not** separately visible there (the pool holds one copy of each string and `C_Map.GetAreaTriggerInfo` already uses all three), so for those the authority is `SearchFlightNodes` itself — it reads all six fields, gates on `if show and node.areaID and node.mapX and node.mapY`, and feeds the pair into `pfMap:AddNode` as `meta.x`/`meta.y`, which `UpdateNodes` divides by 100, so they are **percentages of the zone rect**. Faction comes from the two `MountCreatureID` columns, which is the reference's own gate (the taxi window asks for the mount of the player's half, `0x4a2650`): one column filled is that faction, both is neutral. A row with **neither** is reported neutral rather than dropped, deliberately and with the reason in the code — OctoWoW ships custom flight points and a custom row with unfilled mount columns is still a flight master standing in the world, so a stray icon is the cheaper mistake than a missing feature; the seed logs that count so the choice stays visible. Zone and percentage come from `WorldMapUiData::zone_at`, which asks `map_proj::zone_uv` for containment rather than comparing rects itself, so a node is only ever attributed to a zone whose own map the window would place it inside; where rects nest (every city sits inside its parent zone) the **smallest** wins, because a flight master in Ironforge belongs on the Ironforge map, which is also the map the player is looking at while standing there. 1.12 has no verb that asks this question, so that choice is ours and is labelled as such. **Seeded before the interface loads**, beside the world-map catalog and after it (it reads those rects), and the deadline is tighter than file scope: pfQuest replays its saved tracking selections once on `PLAYER_ENTERING_WORLD` and then calls `this:UnregisterAllEvents()` (`database.lua:131-151`), so a push one frame later is a push after the only read and the layer stays empty for the session. **The rest of the namespace** is the same files and the open window: `GetTaxiPaths` and `GetTaxiPathWaypoints` are `TaxiPath`/`TaxiPathNode` rows pushed beside the node catalog, `GetAllTaxiNodes` and `GetTaxiRoute` answer for the open flight master's window and are empty without one. Each catalog node carries `reachable` as a file fact (some hop ends there); none says whether this character knows it, which the client learns only while a window is open |
| `C_EncodingUtil` (8), `C_FriendList.SetFriendNotes`, `C_Item.GetCurrentItemLevel`, `C_Map.GetAreaTriggerInfo`, `C_SpellBook.GetSkillLineRank`, `C_TaxiMap.GetTaxiNodesForMap`, `C_Spell.IsSpellInRange`/`IsNextMeleeSpell`/`IsRangedAutoAttackSpell`/`ResetsMeleeSwing`, `C_Item.RequestLoadItemDataByID`, `C_LootHistory.*` | not built | Each either guarded by its caller (all of pfQuest's) or behind a user action not yet taken: `SetFriendNotes` on editing a friend note, `SerializeJSON` on sharing a config, `GetCurrentItemLevel` behind `if ShaguScore` (an addon not installed), the hunter range pair on a hunter's bar. None raises in ordinary play as installed |
| `C_Map`'s uiMapID half (14 members), `C_MapExplorationInfo`, `Enum.UIMapType`, `CreateVector2D`, `UiMapPoint` — **the map graph** | done | `script/uimap.rs` builds the graph, `compat/classic_api/uimap.rs` publishes it; supersedes the "nine waypoint members, the layered-art trio, the four-member projection family" clause of the `C_Map.GetAreas`/`GetAreaTriggerInfo` row above. **What 1.12 withholds is not a getter, it is the tree.** Its map is addressed by a `(continent, zone)` pair of *dropdown indices* — a position in two lists, which moves when a zone is inserted — and it publishes no map's rectangle on any other map at all, because the window draws one zone at a time into a fixed 1002x668 frame and never needs to know where that zone sits. A seamless, pannable map is exactly that missing relation: one rectangle per map composed up to a common root. **Built from the realm's own catalog, which is the point.** OctoWoW's `WorldMapArea.dbc` carries 175 rows against stock 1.12's 51 — 124 added (`Alah'Thalas`, `Balor`, `Blackstone Isle`, `Gilneas`, `Grim Reaches`, `Icepoint`, `Lapidis Isle`, `Moonwhisper`, `Northwind`, `Tel'Abim`, `Thalassian Highlands`, the Timbermaw tunnels, Hyjal) and 49 of the shipped rows' world rects re-tuned, measured with `dbc_diff`. A graph transcribed from Classic Era would be the right shape describing a different world. No new DBC read: the graph is a pure function of the catalog `ui_world_map.rs` already pushes, rebuilt inside `set_world_map_catalog`/`set_world_map_direct_areas` so the two cannot disagree. **Era's ids are reused where the map is the same map**, keyed on the `WorldMapArea` **art folder** rather than the zone name, because the folder is the column a realm has no reason to touch — this realm spells Azshara's `Aszhara` and Hillsbrad's `Hilsbrad`, exactly as 1.12 does, while its localized names are the ordinary ones. That join is what lets an Era addon's own uiMapID-keyed data (level ranges, colour grading, flight paths) find this realm's zones. The ids are **read off the consumer's own data files**, which carry the zone name in a comment beside each (`Data/Levels.lua`, `Data/Grade.lua`, `Data/Tones.lua` give the 40 outdoor zones) plus its source constants for the sheet (`WORLD = 947`), the two continents (`CONT_OF = { [1415] = 0, [1414] = 1 }`) and three cities; the other three cities are the gap that contiguous block leaves. A row with no Era counterpart is minted at `100000 + areaID` — unique because `AreaTable` ids are, stable because the id is the realm's own, and clear of anything Era can add. **One realm quirk had to be handled and it is measurable:** this install's `WorldMapArea.dbc` carries a *third* `areaID == 0` row whose art folder is `World` — the world sheet's own row — and the reference's catalog walk (`0x4a5d00`, which selects continents by exactly that column) files it beside Kalimdor and Azeroth. `SetMapZoom(3, 0)` then `GetMapInfo()` answers `World`, and because the row carries `Map.dbc` id 0 its zone list is Eastern Kingdoms' own re-collected, so left in it is a phantom continent holding a second copy of all 39 Eastern Kingdoms zones. It is kept out of the graph rather than merged into the sheet, because its `loc` rect is in map 0's coordinate space while the sheet spans both continents. **Art is answered as paths, not fileIDs**: `GetMapArtLayerTextures` hands back `Interface\WorldMap\<folder>\<folder>N`, so the asset chain serves whichever copy wins — on this install the upscaled pack, `patch-M.mpq`, three copies deep. The 1002x668 / 256x256 layer geometry is the **logical** size, not the shipped pixel size, because the drawn fractions are normalized and a uniform upscale leaves them unchanged; that is the same invariance `map.rs`'s `art_scale` has to *correct* for, and only because `GetMapOverlays` publishes absolute pixels. `C_MapExplorationInfo.GetExploredMapTextures` is the same `WorldMapOverlay` rows and the same reveal gate the stock window draws (`WorldMapFrame.lua:107-160`), in the shape a canvas reads. **Not built, listed rather than stubbed**: `GetMapGroupID`/`GetMapLinksForMap`/`GetBountySetIDForMap` (about maps this client has no concept of) and `C_MapExplorationInfo.GetExploredAreaIDsAtPosition`. A member answering a plausible-looking nothing is worse than an absent one, which `if C_Map.X then` can see. **One harness gap closed with it**: `seat_a_session` now seats the player a world *position* and the per-frame map feed the live client pushes every frame, because every verb that answers *where* the player is reads the position rather than the zone name — with none answering, a map addon draws its art and no player arrow, which the survey's "drew something" column cannot tell from drawing nothing. Corpus roster unchanged by both: 85 ok / 1 fail, digest identical |
| Texture masking, the later-era texture dials, `CreateMaskTexture`, `SetPropagateKeyboardInput`, `EditBox:HasFocus`/`SetCursorPosition`, the frame and font-string pools, `Ambiguate`, `IsModifiedClick`, `GetQuestDifficultyColor` — **what a canvas map draws with** | done | **The mask pair is the one that matters and the one nothing can stand in for.** 1.12 has no texture masking at all — its single masked thing is the minimap disc, cut engine-side — and no idiom reaches the same end, because the whole point is that a *rectangular* texture draws as a non-rectangular shape. A seamless world map is that operation and nothing else: a zone's art is a rectangle of parchment and the map wants it cut to the zone's coastline, so without it every zone draws as a paper rectangle over its neighbours' oceans and labels. The consumer's own changelog names the symptom ("no overlapping parchment rectangles / duplicated sea labels"), and it calls `AddMaskTexture` **unguarded** (`Map/Close.lua:162`). It was affordable because the render pass already had the slot: `UiQuad::mask` is a **screen-anchored** alpha mask, built for the minimap's fixed circle with tiles panning under it — which is exactly `AddMaskTexture`'s semantics, since the mask is another region with its own anchors and the subject keeps only the fragments its alpha covers *at that place*. So the work was plumbing, not a new material: `RegionData::masks` holds the handles, `extract` resolves the first that has both art and a resolved rect, and the host converts it through the same y-flip as the ScrollFrame clip. **One mask per quad, stated rather than hidden**: widening it is a second texture binding and a second uniform on every UI quad in the client. The list is kept whole anyway, because the methods must round-trip and because the *order* decides the winner — first added, which for a stitched map is the land mask, the one that shapes the coast. A second mask is recorded and not applied. Two traps are pinned by tests: a mask region is **skipped at extract rather than marked hidden**, because its rect is what it covers and hiding it would take it out of the layout too; and a mask whose art the archives lack drops the **mask**, not the quad — honouring zero coverage would blank the art it was meant to shape, which reads as the map's own art failing to load. **`SetRotation` on a Texture** was almost free: 1.12 registers it on PlayerModel alone (`0x84f1fc`) but the renderer has carried `RegionData::rotation` since the minimap arrow, so this is the Lua setter for an angle the quad path already negates for the pass's clockwise convention. The map's player arrow and compass rail need it. **`SetDesaturation`** is the fractional form of 1.12's own `SetDesaturated`, rounded onto the one material flag this renderer has (it greys all-or-nothing, not by weight) with the getter answering the caller's own fraction — an approximation, and the honest one, since the only corpus use is dimming art the caller has already decided to dim. **`SetHorizTile`/`SetVertTile` are applied, not stored**: 1.12 reaches the same end with `SetTexCoord(0, n, 0, 1)`, the idiom this renderer already keys its wrap mode on, but has no switch meaning "however many times it takes" because that count is `rect / texels` and 1.12's Lua is never told the texel size — so the flag rides across and the host computes the count once the art has loaded, with an explicit `SetTexCoord` winning. **`SetPropagateKeyboardInput` is stored, not applied**, and the reason is that 1.12's answer is already always-propagate: its key routing hands the key to the binding system regardless of what a handler did, so there is no swallow mode for `false` to select. Refusing it costs a caller its whole key path — `Map/Sketch.lua:579` arms a catcher frame and flips the flag *inside its own handler*, so a nil method raises once per keypress. **`EditBox:HasFocus` publishes a fact this client already tracks** (`Model::focused_editbox`, the reference's own `DAT_00cf4dc8`) and simply never exposed; it is called unguarded inside an `OnEditFocusLost` callback, so a nil method raised every time a search box lost focus. `SetCursorPosition` lands through `HighlightText`'s own clamp and UTF-8 snap with the selection collapsed, so there is one definition of where a caret may sit. **`CreateFramePool`/`CreateFontStringPool`** supersede the "not built: nothing calls either" note in `pools.rs` — a canvas map pools a frame per pin and a FontString per label, and calls both at file scope the way pfUI calls `CreateTexturePool`. Upstream's mixin and default-resetter names are kept, because a caller passing `FramePool_HideAndClearAnchors` **by name** needs them. The frame factory names its frames `<parent>-<type>-<n>` as upstream does, which matters: a pooled frame has to be reachable by name for a template's `$parent` children to resolve. **`IsModifiedClick` composes two verbs this client already answers** rather than adding state: 1.12 has the modified-click *bindings* (`GetModifiedClick`/`SetModifiedClick`) and its own FrameXML tests the key itself, but registers no predicate doing both steps. `GetQuestDifficultyColor` is a **forwarder** to 1.12's own FrameXML `GetDifficultyColor`, so the colours are the player's chain's and the two spellings cannot drift. `Ambiguate` is the identity on the part that matters — 1.12 has no connected realms, so a name here carries no realm — with the `-Realm` split still applied, because a custom realm can hand out a hyphenated name. **Three stay unbuilt, with reasons**: `GetUnitSpeed` (1.12 sends no speed field for any unit, so the only honest answer is the absent one — and its caller already falls back to a distance-over-time estimate of its own, which is a better number than anything this could invent), `GetAddOnMemoryUsage`/`UpdateAddOnMemoryUsage` (per-addon attribution needs a per-addon Lua allocator this VM does not have; both callers are guarded and print a debug line), and `Texture:SetAtlas`/`C_Texture.GetAtlasInfo` (1.12 ships no atlases, and every call site here is gated on `GetAtlasInfo` answering, so the absence *is* the working path). Corpus roster unchanged: 85 ok / 1 fail, digest identical; the 12 data-half reds are byte-identical to HEAD's |
| The Era **map canvas** (`assets/ui/MapCanvas.lua`), `Frame:CreateLine`, `C_Texture.GetAtlasInfo`, `Frame:IsMouseOver` — **openmap draws** | done | **What 1.12 withholds here is a framework, not a verb.** Its world map is a fixed 1002x668 frame showing one zone: twelve detail tiles, a hit button over them, POI buttons in its coordinates, two dropdowns. No canvas, no pan, no zoom, no pins, and no notion of where one map sits on another. Every map addon written after 4.0 drives the *canvas* framework instead — a scaled, pannable child frame, pins acquired from pools at named frame levels, and data providers notified on every map, view and scale change — and there is no stock 1.12 file to migrate from because there is no stock feature. Same footing as `CompatTemplates.xml`: a FrameXML-era name addons reach for, which this client provides or the addon does not run. **The one constraint that shaped every decision: `WorldMapFrame` already has eight consumers on this install** (Atlas-CFM, FlightMap, LevelRange-Turtle, pfQuest, pfUI, pfUI-locplus, SoftSpoken, SoftSpoken_Places), all 1.12 addons that anchor icons to `WorldMapDetailFrame` and `WorldMapButton` and read the `(continent, zone)` selection. So nothing is replaced: the canvas is **added** as `WorldMapFrame.ScrollContainer` and reparents those two frames **into** itself. At rest it is the rect they had, at scale 1 with no pan, so the stock window is pixel-identical — and the payoff is that the 1.12 art and every icon anchored to it now pan and scale **with** the canvas for free, which no amount of per-addon work could achieve. `SetMapID` moves the 1.12 selection too (`BenillaSelectMapID`/`BenillaMapIDForSelection`, the one join between the selection and the graph), so the two can never show different places. **Clipping comes from a real ScrollFrame**: Era's container is a plain Frame with `SetClipsChildren`, which this client has no verb for, but it clips a ScrollFrame's scroll child *and every descendant of it* from one shared source (`script/clip.rs`) in both the draw pass and the pointer hit-test — so the canvas is a ScrollFrame and drawing and hitting agree. **The base-art layer is a proxy, not the frame.** A canvas addon hides `detailLayerPool`'s layers while it draws its own; `Hide()` on `WorldMapDetailFrame` would take the POI buttons and every addon's icons down with it, because they are its children and its siblings' children. Switching off its BACKGROUND and ARTWORK **draw layers** removes exactly the stock tiles, the exploration overlays and the hover highlight — regions, all three — and leaves every child frame drawing. **Four regressions found by measurement, each of which looked like something else.** (1) *The anchor cycle*: anchoring the container to the detail frame and then reparenting that frame into the container's child is a cycle, and a cycle resolves to nothing — the symptom was `WorldMapButton:GetCenter()` answering nil inside the stock hover pass, a raise in the client's file. (2) *The base scale*: a layer whose `minScale` is below 1 opens the map zoomed **out** of its own window, measurable as a 300x200 canvas floating in a 1002x668 container; the canvas is sized to the layer and the container is the rect that layer filled, so 1 is already the whole map. (3) *`dataProviders` is a set, not an array*: callers iterate it with `for provider in pairs(...)`, which binds the **key**, so an array handed the loop the number 1 and the next line indexed a number — inside the addon's own startup, which caught it, printed it and left the whole addon disabled with no error anywhere. The same trap `pools.rs` already names for `activeObjects`. (4) *The hovered-zone label rode into the canvas*: `WorldMapFrameAreaFrame` hangs off `WorldMapButton` in 1.12's own XML, so reparenting the button put it inside the **zooming** child — and its label is a 102 px THICKOUTLINE FontString, so at zoom 2.5 every letter is a 261 px glyph. Measured in grom's 2026-11-02 run: one `ui_text: a 261.10907 logical-px request … past the 256 ceiling` and then **20 `glyph sheet full … resetting at the frame boundary`**, one per hover, each costing every string on screen a frame — the map "flashing the interface". It is chrome, not map content, so it goes back on the window anchored to the container's top, which at rest is the pixel it was already at. **`Frame:CreateLine`** is a new region shape and nothing stands in for it: a line between two *moving* points is a rotated quad whose angle and length both change every frame. It is a Texture carrying two endpoints (`RegionData::line`) rather than a `RegionKind` of its own, because callers paint a line with `SetColorTexture` and `SetVertexColor` exactly as they paint a texture; it draws through `UiQuad::corners`, the explicit-corner path the cooldown wedge already uses. Its rect is the box of its ends plus half the thickness, so `GetLeft` and the clip have something true to read. **`C_Texture.GetAtlasInfo` answers nil for every name, and the nil is the answer** — 1.12 ships no atlas table and no atlas sheets — but registering the *getter* is what makes the common guard `not C_Texture or not C_Texture.GetAtlasInfo or C_Texture.GetAtlasInfo(name)` take its fallback branch instead of calling `SetAtlas` on a client that has no atlases; with the namespace absent the first two disjuncts are true, and that raise is what disabled the addon one step earlier. **`Frame:IsMouseOver`** is a method spelling of FrameXML's own `MouseIsOver`, which 1.12 has as a function and 2.0 moved onto the widget. **The harness grew a second surface, and that is a measurement finding worth keeping.** 1.12's world map is a `UIPanelWindows` entry with `area = "full"`, and its own `ShowUIPanel` **hides `UIParent`** — so while the map is up nothing else in the interface draws at all. Opening it at the end of the ordinary render probe dropped the corpus's "drew something" column from 37/86 to **18/86**, and the nineteen it lost were ordinary addons whose frames hang off `UIParent` (minimap buttons, a threat meter, an auction helper), none of which had changed. So the map is its own pass, read after the ordinary one and unioned in, and the stock map is opened and closed once **before** the render baseline so the regions its first update creates lazily (`WorldMapOverlay*`, `WorldMapFramePOI*`) are the client's and not the surveyed addon's. Per-addon result: **no addon lost a single quad and nineteen gained** — pfQuest 374 → 911, pfUI 1063 → 2259, ShaguDPS 363 → 938, Atlas-CFM 294 → 410, and SoftSpoken_Places moved verdict from `overlay(3)` to `own(50)`. That whole surface had simply never been driven. **Result**: OpenMapClassic now reads 1/1 on all five columns — loads, session start, UI probe, **drew something**, **survived being used** — with the stitched map active over **74 of the realm's own zones**, its custom ones included (the harness's seated zone resolves to `102040`, a minted id for Alah'Thalas). Corpus roster unchanged at 85 ok / 1 fail; the 12 data-half reds byte-identical to HEAD's |


## The offline UI-load harness — why 349 tests were failing, and what is fixed

Found while answering "is anything broken?": `cargo test` with `WOW_DATA` set had **349 failures**
that had been invisible, because every data-backed test silently *skips* without that variable and
no routine run set it. None was a product fault — the live client's own log has no loader errors at
all — but they meant a large slice of the integration suite was not actually exercising anything.

Two of the four causes are fixed, **349 → 286**.

| Cause | Count | Status |
|---|---|---|
| A harness loads one XML on its own, so a template an earlier TOC entry defines is simply absent. The loader only **warns** and builds the frame without its art, so the test passes against a different, artless frame than the client draws — a silent wrong answer, not a failure | 120 (`StaticPopup.xml` ← `MoneyInputFrameTemplate`, `ItemButtonTemplate`) + 52 (`PaperDollFrame.xml` ← `UIDropDownMenu_Initialize`) | **fixed** — `test_ui.rs`'s new `PREREQS` table, with the reference TOC's own line numbers as the proof of order, and a per-VM ledger so a prerequisite seated once is not built twice (these files are not virtual-only; each builds concrete frames too) |
| The realm's own FrameXML reads a **player at file scope** — `Turtle_ShopUI.lua:28` and `Turtle_TransmogUI.lua:17` both run `strlower(UnitRace("player"))` in their main chunk, which raises on nil and takes the file with it, leaving every `*_OnLoad` it defines undefined and each of its frames failing in turn. Six errors from one missing unit | 32 | **fixed** — `load_default_ui` seats a minimal `PlayerRecord`. Not a fiction: that function is only ever reached offline (tests and `addon_harness`), and in the live client FrameXML loads *on entering the world*, where a player always exists. The offline load was the one diverging from the running client |
| `FloatingChatFrame.xml` needs a deep chain — `ChatFrame`, `GameTooltip` (for `TOOLTIP_DEFAULT_COLOR`, which lives there, not in `Globals.lua`), `UIDropDownMenu`, `UIMenu`, `UIPanelTemplates`, `UIParent.lua`, `GlobalStrings.lua` for the `EMOTE<n>_TOKEN` sort | 137 | **not fixed.** The chain was walked to the end and *does* make the file load clean in isolation — but auto-seating it inside every harness made the suite **worse** (286 → 363): these are heavy files that build frames, and harnesses which deliberately use a minimal VM then fail different assertions (`SetFont` with a nil font). Reverted. The fix is per-harness seating, not a global table |
| Reference-vs-OctoWoW data assertions (`ChrRaces.dbc` row count, `AUTH_BANNED` not patched by `Localize()`, chooser catalog size) and knock-ons | the rest | **not fixed**, and arguably not bugs: the tests pin a stock chain, this install is a modified realm |

**The lesson worth keeping**: a loader that *warns* on a missing template rather than failing turns a
harness gap into a passing test that measures the wrong frame. `load_ui_strict` exists precisely to
catch that — the 120 were tests that already used it, which is why they showed up at all once the
suite was actually run with data.


## `AttackTarget` and the OctoWoW radio

| Area | Status | Notes |
|---|---|---|
| `AttackTarget()` | done | A **stock 1.12 engine global** (`0x489b50`, `reference/1.12-globals.tsv`), not a ClassicAPI backport — it was simply never built. pfUI's nameplates call it on a click that targets a hostile (`modules/nameplates.lua:1930`), so every such click raised: 48 in one logged session. Queued as `SelectionRequest::AttackTarget` and handed to **the binding's own system** rather than acted on where it lands — the reference reaches one body from both this global and the Attack action (`0x612df0`), and that body is `ui_action::drain::attack_target_binding`, which already owns the attack-actor refusals, the engaged/not-engaged toggle and the "no target, acquire the nearest" arm. A second copy beside it would be a second opinion about when a swing is legal |
| OctoWoW radio — the minimap button | done | The realm bakes **two** files into its FrameXML that benilla's manifest did not carry: `EverlookBroadcastingCo.xml` (its TOC 129) builds the `EBC_Minimap` boombox button, and `OctoRadioPlaceholder.lua` (146) hangs the station menu off it. The order is load-bearing, not cosmetic: the radio file's first line is `if not EBC_Minimap then return end`, so with only the second one the UI silently does nothing. Both added in the chain's own order; verified in a loaded VM that the button exists, is shown, and that the radio hooked its `OnClick` |
| OctoWoW radio — the audio | done | `sound/http_stream.rs`. The fetch is a **plain socket**, not an HTTP crate: the endpoint was probed first and answers `200`, `Content-Type: audio/mpeg`, `Connection: close`, no redirect, no chunked encoding, body a bare MPEG frame stream over plain `http://` — a dozen lines of `TcpStream` against a client that otherwise makes no network calls and has no HTTP dependency to reuse. `Icy-MetaData: 0` is sent so the server does not splice title metadata between frames, which would decode as a click every few seconds and look like a decode bug. **kira's own symphonia decoder cannot carry this**: it reads `n_frames` out of the codec parameters and fails `UnknownSampleRate` when absent (`streaming/decoder/symphonia.rs:45`), which is what a live stream reports — so `RadioDecoder` implements kira's public `Decoder` trait instead, keeping the sample rate (MP3 carries it per frame header) and answering the duration itself as a day at the stream's own rate. No kira patch. Verified against the live station end to end: 44.1 kHz, 46,080 real frames decoded, peak amplitude 0.486. Deliberately absent, each a named failure rather than a wrong stream: TLS (the `https://` DBC rows have plain-http twins), redirects, chunked bodies, reconnect-on-drop. One cost worth knowing: the connect is spent on the **main thread**, because kira probes the source while building the sound — bounded at 2s so a dead station is one stutter, not a freeze |
| OctoWoW radio — the Off button | done, **a deviation** | Off is a bare `StopMusic()` (`OctoRadioPlaceholder.lua`'s `TurnOff`). The reference's `0x460450` never touches the zone track `[0xb06cc4]` on its NULL arm, and ordinarily neither does this — a `StopMusic` must not silence zone music. But the radio arrives as `SMSG_PLAY_MUSIC`, which lands on *that* slot here, so Off stopped a slot the radio was not in. **Where the reference puts server-pushed music is recorded in `zone.rs`'s own header as untraced**, so the slot it lands on is this client's assumption rather than a transcribed fact, and the realm's addon is the evidence against it: its comment says zone music "stays on and resumes", which only holds if `StopMusic` reaches the radio and nothing else. Narrowed to a *live stream* on the slot, so an ordinary event track — which no Off button exists for — is untouched, and the zone pump is rearmed so zone music comes back. Both halves pinned by tests; reverting the narrowing fails the first and not the second |
| ~~OctoWoW radio — the audio~~ (superseded) | — | A station click sends `.radio <n>` as a SAY chat command; the server answers with `SMSG_PLAY_MUSIC` naming a `SoundEntries.dbc` row whose *file* is a live HTTP stream URL. Confirmed against the real DBC rather than taken from the addon's comment: seven of them, e.g. `http://radio.octowow.st/listen/booty_bay_pirate_radio/radio.mp3`. `SMSG_PLAY_MUSIC` is already handled and the mixer already decodes MP3 (kira's `mp3` feature, exercised by `mixer.rs`'s own test against a real chain file) — what is missing is only the *fetch*: every kit path today resolves inside the MPQ chain (`Sound\Music\...`), and nothing recognises an `http(s)://` file or streams one. Needs an HTTP client dependency and a progressive feed into the music slot, since a live stream has no end to read to |


## pfUI's options panel, and two more coercion gaps

Both of the panel's "it applied but it does not look applied" complaints were the same shape: a
1.12 binding where the reference **coerces** and this client did not. Neither lost a setting —
the values round-tripped correctly the whole time, which is what made them look like persistence
bugs rather than display ones.

| Area | Status | Notes |
|---|---|---|
| `CheckButton:SetChecked()` with **no argument** | fixed | The reference reads its argument through `0x6f1c10` with a **default of 1** (`0x799c77`), so a bare call *checks*. Ours unchecked — and `button.rs`'s own comment already said so ("here a missing argument unchecks… where the reference checks for a missing one"), a known divergence nothing had reached until pfUI's config panel did. It restores every ticked box with exactly that call (`modules/gui.lua:336`), so every setting the player had on showed as off after a reload, which then invites re-ticking, which sets pfUI's `settingChanged` and demands another `/rl`. mlua folds an absent argument and an explicit `nil` into one `Value::Nil`, so the binding now reads **arity** via `MultiValue`: `SetChecked()` checks, `SetChecked(nil)` still unchecks (FrameXML passes conditions that way). Both halves tested |
| `Texture:SetTexture("r","g","b","a")` | fixed | `lua_isnumber` is the reference's gate between the path and colour forms, and in 5.0 it is **true for a numeric string**. Ours matched only `Value::Number`/`Integer` on the first argument, so a numeric string fell into the path arm and loaded nothing — every colour swatch in pfUI's panel was black until clicked, the click being the one path that passes real numbers. The swatch stores a colour as `"0.05,0.15,0.15,0.75"` and hands `SetTexture` what `strsplit` returns, which is four strings (`modules/gui.lua:188`). The trailing channels already coerced (`coerced_opt_number`) — the inconsistency was the first argument alone. A numeric second argument is required too, so a one-argument path that happens to look numeric stays a path |
| Guild "N online" before the guild pane is opened | **deviation** | Not a bug: 1.12's FrameXML never asks for the roster at login. Its only unprompted `GuildRoster()` is on a `GUILD_ROSTER_UPDATE` *while the guild pane is visible* (`FriendsFrame.lua:705-711`), so a panel addon reads 0 until something opens that pane or its own poll comes round — 60 seconds for pfUI (`modules/panel.lua:396`). Faithful, and also a minute of wrong number on every login for a count the server answers immediately if asked. Now asked **once**, on the `GE_MOTD` that vmangos sends before any roster (`CharacterHandler.cpp:558`), through the same 10 s throttle every other request takes. Armed only when no roster is held, so a mid-session MOTD edit does not re-ask |


## Minimap player arrow scale, and ColorPickerPlus's TOC

| Area | Status | Notes |
|---|---|---|
| `Minimap` player-arrow scale | fixed | The arrow is engine child 9 (`minimapPlayerModel`, `0x4ee260`), a `Model` an addon can reach and scale — pfUI's minimap module finds it by walking `Minimap:GetChildren()` for the unnamed `Model` whose model names `MinimapArrow`, then calls `SetScale` (`modules/minimap.lua:41-54`). The search worked here; what did not is that **this client draws the arrow itself**, sizing its quad from the map's side length and two constants, and never reading that child. So the setting moved nothing. The factor now rides [`QuadContent::Minimap`] as `arrow_scale`, **relative to the map's own scale** so the map is counted once, and `minimap::player_arrow_geometry` applies it to both the quad and its authored centre offset — the offset too, or the art drifts off centre as it grows. Tested on both sides of the seam: the extract carries it, and the geometry applies it |
| `ColorPickerPlus`: two "not found" warnings | **not a bug** | `ColorPickerPlus.toc`'s `## Notes:` wraps onto two unprefixed continuation lines, and a TOC line that does not start with `#` is a file entry. The reference's parser does the same thing and fails to find them just as silently; the addon loads and runs regardless (`ColorPickerPlus.lua ran`). A malformed TOC in the addon, not a loader fault — worth leaving loud rather than teaching the parser to guess which unprefixed lines are prose |


## The `MOD` blend, and the fullscreen tint that drew white

`SetBlendMode("MOD")` is EGxBlend 4, `glBlendFunc(GL_DST_COLOR, GL_ZERO)`: the quad **multiplies**
what is already in the target. The UI pass used to draw it as straight alpha — one pipeline served
BLEND and ADD, the shader emitting `(rgb·a, a)` or `(rgb·a, 0)` into a single
`(One, OneMinusSrcAlpha)` state — because no scalar source alpha can stand in for a per-channel
destination factor, and the mode had no caller worth a second pipeline.

It had one. **Nine of Cinematic's ten colour-tint presets are MOD** (`Tint.lua:21`), and the tint is
a fullscreen texture over `UIParent` at BACKGROUND strata. Its colour is built to be multiplied —
`grade()` returns `1 − (1 − c)·strength` with **alpha 1**, i.e. white at strength 0 and the tint
colour at strength 1 — so drawn with straight alpha instead it is an *opaque near-white quad over
the whole screen*. Measured in grom's 2026-11-02 recording: 16.8 s of `srgb(255,255,255)` across
the world, the UI still drawn on top of it, starting the instant he picked a profile.

Fixed where the blend belongs, in the pipeline: `UiQuadMaterial` now carries a `modulate` flag that
is a **specialization key** as well as a uniform, and `specialize` gives it
`src_factor: Dst, dst_factor: Zero` with the destination's own alpha kept — the same state, off the
same `0x70c190` table, that the world's Mod batches already use (`benilla-assets/src/materials.rs`).
The shader returns the multiplier un-premultiplied, because neither alpha appears in that formula.
Runs no longer merge across the flag, so a MOD quad gets its own batch.

Two more faults sat on the same path, each enough on its own to white the screen out, and both are
fixed with it:

- **A colour fill and a gradient were alternatives, and the fill won.** `extract.rs` read
  `data.fill.or_else(|| data.gradient.map(midpoint))`, so a region that set both drew the fill and
  the gradient was dropped. They are not alternatives: `<Gradient>` writes the four **vertex
  colours** (`+0xb8`, `0x77304d`), which `loader/regions.rs` already reads as "unlike `<Color>` it
  tints the art". A region carrying both now draws their product. Cinematic's tint is exactly that
  shape — `SetColorTexture(1, 1, 1, 1)` once, re-gradiented a few times a second — and so is its
  vignette, whose four edges were drawing as **opaque white bars**.
- **`SetGradient` ignored retail's colour-object form.** 1.12 takes six loose numbers; retail takes
  `(orientation, fromColor, toColor)`. This client answers `CreateColor`, so an addon that
  feature-detects takes the object path and never tries the numbers — Cinematic's helper does
  exactly that, inside a `pcall` whose success *is* the feature test (`Tint.lua:546`). The stops
  each coerced to 0 through `as_f32`, the call still **succeeded**, and the gradient it set was
  black. Both spellings now read a colour object when the first stop is a table.

The lesson is the shape of it: a compat layer that answers `CreateColor` has promised the rest of
that era's call shapes too, and a blend mode the parser accepts but the renderer ignores is a
silent lie that only shows up as something enormous.

## A wgpu validation error no longer ends the session

A `pbr_prepass_pipeline` failed shader-interface validation 42 minutes into a session, right
after a `/reload` queued a burst of live pipeline specialization, and **killed the client** —
wgpu's uncaptured-error handler panics by default. One bad pipeline out of 1,635.

`gpu_errors.rs` replaces that handler: the error is logged at `ERROR` with its full text, the
resource fails, and the draw that wanted it is skipped. A missing shadow instead of a lost
session — which on a hardcore realm is the difference between a graphical glitch and a dead
character. `WOW_WGPU_FATAL=1` restores the panic for a session spent hunting one.

Distinct errors are each reported once and then tallied on a widening scale (1, 2, 4, 8…), so a
per-frame repeat neither scrolls the log away nor disappears from it. That is the one property
of the fatal handler worth keeping: you noticed.

**The underlying mismatch is not fixed and is not yet diagnosable.** The failing variant is
unidentified because our pipeline watcher logs each pipeline the frame after it first appears,
and this one was queued and failed its async compile inside the same frame — the last one
recorded is `[1634]`, the failure is `[1635]` or later. A frame-based watcher always loses that
race. With the handler non-fatal the next occurrence logs the error text itself, which names the
pipeline label and the mismatched location; that is the missing half.


## `/cal` and the keyring toggle

| Area | Status | Notes |
|---|---|---|
| `/cal` (OctoCalendar) | fixed | Another pair of **baked FrameXML components our manifest did not carry**, the same shape as the radio: `OctoCalendar\*` (7 files, which define `/cal`, `/calendar` and `/octocal` at `OctoCalendar.lua:925-928`) and **AIO** (6 files, the realm's client↔server transport), in the chain's own order — the calendar registers an AIO handler at load and queues its guild-permission request until AIO is up (`:919-920`), so AIO has to come first. Verified in a loaded VM: the slash handler exists, `AIO` is non-nil, and invoking `/cal` opens the frame without raising. Harness 15/15 clean |
| pfUI's keyring show/hide button | fixed, **two bugs** | pfUI's bag module is `GetContainerNumSlots(-2)` slots normally and `GetKeyRingSize()` when showing (`modules/bags.lua:202-203`), so hiding is exactly "the container API reports nothing for the keyring". The feed reported a real count, both arms agreed, and the button did nothing. **`num_slots` is now 0** — nothing in stock FrameXML ever calls `GetContainerNumSlots(KEYRING_CONTAINER)`, because the keyring is sized by `GetKeyRingSize`'s scan everywhere, which is only worth writing if the container API does not answer for it. **And every addressable slot is now fed**, where the old code fed only as many as a level ladder allowed: `GetKeyRingSize` is FrameXML and it *scans* — 32 `GetContainerItemInfo` calls for the highest filled slot, rounded up to a multiple of four (`ContainerFrame.lua:816-844`) — so a key in a high slot was invisible to it. The ladder itself was removed: its doc claimed stock `GetKeyRingSize` reads `UnitLevel`, and **`UnitLevel` appears nowhere in `ContainerFrame.lua`** |

**Still missing from the manifest** after this, measured by diffing the realm's `FrameXML.toc`
against ours: 27 entries across `Turtle_ArenaUI` (5), `Turtle_GuildBankUI` (2),
`Turtle_BarbershopUI` (1), `OctoToolReqTip` (2), `OctoLocale` (5, non-enUS), and one file each for
`OctoChallengeTip`, `OctoGhostGate`, `OctoRestedTooltip`, `OctoWarModeOffer`,
`OctoWowWarModeConfirm`, `RestoreBugCommand`, plus six stock-ish ones (`Globals.lua`,
`Overrides.lua`, `Hooks.lua`, `StatsFrame.xml`, `ChronoboonTimers.lua`, `SpellChatLinks.lua`).
Each is a feature that is simply absent rather than broken, and they are worth adding as a batch
with the load checked after each.


## Video settings: the Apply that never committed, and the missing resolution row

| Area | Status | Notes |
|---|---|---|
| Graphics settings not persisting | fixed | `OptionsPage_Apply` wrote each pending row's CVar and stopped. For a **latched** row — `gxVSync`, `gxResolution`, `gxWindow` — that write is *staged* in `Row::pending` and only lands on `Cvars::commit_latched`, which runs on `RestartGx` (`video.rs`). Nothing in the options window ever called it, so a latched change stayed pending for the whole session, never reached the live value, and so was never written to `config.toml` either — vertical sync looked accepted and was back on after a relaunch. `OptionsPage_Apply` now calls `RestartGx()`, which is what the reference's own video options do on Apply |
| No resolution row in the options window | fixed | The CVar, the three verbs (`GetScreenResolutions`, `GetCurrentResolution`, `SetScreenResolution`) and the monitor enumeration all existed; the window simply had no row, so there was no way to resize from inside the game. Added between Display Mode and Vertical Sync, built from the real list at `OnLoad` and backed by the **index** verbs rather than `gxResolution` directly — `GetCurrentResolution` reports the live window where the CVar is the windowed size, and in borderless fullscreen those differ |
| "benilla is running at 1080p" | **not a fault** | It was already at the monitor's full 2560x1440: `video: BorderlessFullscreen(Primary), 2560x1440 logical / 2560x1440 physical (scale 1) [wayland]`. Worth recording because the absent resolution row made it impossible to confirm from inside the game, which is how it came to be doubted |
| World tooltip rebuild raises `OnShow` | **fixed** | A rebuild for a new subject ran `clear_content` — wiping every line, an addon's appended ones included — and then `show_or_hide_empty`, which is a **no-op on an already-shown frame**. So the addon was never told to put its lines back. The reference never meets this because 1.12's plates publish no tooltip; benilla's do (`target/hover.rs` feeds `Hovered` from a V-key plate, as the reference's plate `OnEnter` `0x7cb850` publishes the mouseover), so moving between a mob and **its own nameplate** rebuilds over a tooltip that never hid. Diagnosed from the player's own report that hovering from empty sky worked while mob ↔ nameplate did not — the sky case hides the tooltip first, which is exactly the missing transition. `world_tooltip_unit` now hides before rebuilding; it is already gated once-per-subject-change by `ui_tooltip`'s driver, so this is one hide/show pair per new subject and both land before the frame paints. Consumers: pfQuest's objective annotation (`pfQuest/map.lua:253`) and pfUI's `GetUnitGUID` reader (`modules/tooltip.lua:81`) both hang off `OnShow` |
| `GameTooltip:GetUnitGUID` on a **world hover** | **fixed** | The getter was built earlier and worked from a Lua `SetUnit`, but returned *no values at all* for the unit under the cursor — the case that matters, since every consumer is on the tooltip's own show. Cause: the mouseover snapshot carried `guid == 0`. `SnapshotCtx::full` assigns `s.guid`, but the world-hover path (`ui_tooltip/mod.rs`) builds its snapshot the long way — `snapshot()` then `enrich_unit()` — and `enrich_unit` **took a guid and never stored it**. `tooltip_unit.rs`'s `render_unit` records the guid only when non-zero, so the tooltip's `unit_guid` stayed `None` and the getter answered nothing. Assigned in `enrich_unit` rather than at the call site, so the two snapshot paths cannot disagree again. **Blast radius beyond the tooltip**: `UnitGUID("mouseover")` filters on `guid != 0` too, so it was nil for every hovered unit. Measured consequence: pfQuest's objective annotation (`pfQuest/map.lua:253-290` — a frame parented to GameTooltip whose `OnShow` keys on this getter's first return) silently never ran, so a hovered mob never showed which quest it counts for. Found only by instrumenting the live handler: it fired 3 times with the getter empty, which is also what made `tostring(GameTooltip:GetUnitGUID())` raise "value expected" |
| Secure-attribute click dispatch (`type1`/`type2`/click-cast) | **built** | `SetAttribute`/`GetAttribute` were built as a bare key/value store, with this file's own header calling that "honest" about not claiming modern WoW's restricted-execution subsystem. The line was in the wrong place: a frame that stores attributes and does nothing when clicked is not a documented limitation, it is an inert frame. **pfUI drives every one of its unit frames this way whenever Clique is absent** — which is the default — setting `type1="target"`, `type2="menu"` and `EnableClickCast()` and installing **no `OnClick` script at all** (`api/unitframes.lua:1320-1326`). So the player frame could not be clicked to target, right-clicked for its menu, or used for click-casting, and neither could any other unit frame. Dispatched in `frame.rs`'s `dispatch_attribute_click`, called from `button.rs` **after** the `OnClick` handler for the same reason the nameplate selection is — a frame may have both and a raising hook must not eat the action. Handles `target`, `menu` (through `ClassicAPI_ToggleUnitMenu`, the same entry pfUI's own Lua path calls, so the two routes open one menu), `focus`, `spell` (cast on the frame's `unit`, which is what click-casting means) and `macro`/`macrotext`, with `shift-`/`ctrl-`/`alt-` prefixes falling back to the unmodified binding as the reference's lookup does. **What is dispatched is the action, not the security model**: no taint, no protected call, no combat lockdown — none of which 1.12 has |
| nampower's `*_SELF` aura edges | **built** | `BUFF_ADDED_SELF`/`BUFF_REMOVED_SELF`/`DEBUFF_ADDED_SELF`/`DEBUFF_REMOVED_SELF`, over the diff that already produced the `*_OTHER` pair — the player was **explicitly skipped** there, with a comment saying this half was unbuilt. Its helpful half is diffed separately because the halves fire different events. Why it matters: DoiteAuras reads the whole aura block **once**, at `PLAYER_ENTERING_WORLD`, and then relies entirely on these four (`UpdateAuras` is called nowhere else), so with none fired its table froze at login and every buff gained afterwards read as missing. Upstream has **eight**; the `BUFF_*_OTHER` pair is deliberately not produced — it would mean diffing the helpful half of every streamed unit on every edge for no reader — and `AuraEdge`'s three variants say so rather than leaving a dead arm firing events the gate must then allow. **Gate note**: routing the names through a `&str` parameter compiled and left `reference_ui.rs`'s event walker blind (it reads the literal at the call site), including to the two `*_OTHER` names already declared; the literals are back at the fire sites for that reason |
| Aura feed ordered before the `PLAYER_ENTERING_WORLD` fire | **fixed** | `feed_auras` and `feed_units` both sat in `UnitFeed` with **no ordering between them**, and `feed_units` is what fires `PLAYER_ENTERING_WORLD`. Whether an addon reading the aura block in that handler saw it was down to Bevy's ambiguous order — which is why DoiteAuras worked on a fresh login and broke after a `/reload`. A new `UnitFeedDispatch` set wraps `feed_units` alone so a sibling feed can order itself ahead of the fire; `feed_auras` now does. Same reasoning `feed_units` already applied internally to the XP pair ("ahead of the `PLAYER_ENTERING_WORLD` fire so its first update reads it") |
| `PlaySoundFile` on an addon's `.ogg` | **built** (decoder) | Not an API gap — the binding and the loose-file read were already right; kira was built without the `ogg` container and `vorbis` codec features, so `sfx_from_bytes` returned an error for every Vorbis file and `sound/ui.rs` logged it at `debug!`. Silent alerts with nothing in the log. **75 `.ogg` files on this install**: DoiteAuras (57), BigWigs (11), unitscan (3), HCWarn (2), TWThreat and Cleanup — so every one of those addons' alerts was dead, including HCWarn's hardcore death warnings. AI_VoiceOver ships `.mp3` and always worked, which is what made it look like an addon-specific problem. Stock 1.12 plays wav and mp3 only; the Turtle/OctoWoW client these addons are written for plays ogg, which is why they ship it — the deviation is from 1.12, toward the client the player actually runs. Covered by `sound::mixer::tests::an_addons_ogg_decodes`, gated on the player's own addon folder the way the chain tests are gated on a WoW install |
| `LOCALIZED_CLASS_NAMES_MALE` / `_FEMALE` | **built** | Published by `script/class_info.rs` whenever the app feeds the class table, from the same two `ChrClasses` columns `C_CreatureInfo.GetClassInfo` answers from: keyed by `classFile` (`WARRIOR`), valued by the display name (`Warrior`). Half of this pair was already here and the other half missing — `ClassInfo::class_file`'s own doc names these tables as what FrameXML keys on, and `compat/classic_api/lua_ext.rs`'s `tInvert` exists *because* pfUI flips this one (`pfUI.lua:227`). With the table absent that flip inverted nil, so `pfUI.env.L["class"]` was **empty** (measured: 0 entries against the live chain) and every lookup through it silently found no class — the guild roster's name colours and class icons (`modules/socialmod.lua:18`), the friends list's, and `modules/panel.lua:359`. Nothing raised, because the module tests `if class then` and skips, which is why it read as "pfUI just doesn't colour those lists here". Both tables carry the same string: 1.12's `ChrClasses.dbc` has one name column, so the gendered pair later clients ship cannot be derived — publishing `_FEMALE` as a copy is what this data honestly supports, and omitting it would hand a caller nil where its sibling answers. Absent, not empty, on a run that never fed the table |
| `C_Spell.GetSpellMechanicByID` / `GetSpellEffectMechanics` / `GetSpellPowerCost` | **built** | One probe for all three (`SpellDbcExtras`): same `Spell.dbc` row, same install site, and a caller asking for either has already paid the lookup. Its own probe rather than columns on `SpellLookup`, which has eleven construction sites with no answer for them. **`GetSpellMechanicByID` is three-way** and the consumer spells it out: nothing for an id no spell owns, `0` for a real spell with no mechanic, the id otherwise — it replaces a hand-kept spellID → mechanic table, so collapsing "unknown" into "none" would reclassify crowd control as plain damage. The enUS name is the second return, from `SpellMechanic.dbc` (which this tree already parsed). **`GetSpellEffectMechanics` is the per-effect sibling**, `EffectMechanic[3]` as `{m1, m2, m3}`, and it is not the same question: vanilla puts some mechanics on an effect rather than on the spell, so Rake's bleed answers `{0, 15, 0}` where `GetSpellMechanicByID` answers 0 — a macro conditional asking whether its target is bleeding gets the wrong answer from the spell-level column alone. Same three-way shape (nothing for an unknown id, three zeros for a spell with no mechanic anywhere). `SpellDisplay` already parsed the column for the cast-immunity scan, so this cost a field on the probe payload and nothing else. Its absence was one raise a session from `SuperCleveRoidMacros/ClassicAPI.lua:267`, which calls it unguarded. **`GetSpellPowerCost` answers a LIST** (`costs[1].cost`), one row, since 1.12 has a single cost per spell; it is the flat `manaCost` column **without** the reference's per-level and percentage terms (`GetPowerCost` `0x6e31b0`), which need the caster's level and max power — stated because it is the base cost a macro reader wants, not what a scaling spell would actually spend |
| nampower `GetUnitField` / `GetSpellRecField`, version 4.1.3 | **built** | `GetUnitField(unit, field)` is nampower v3+'s window onto the raw `UNIT_FIELD_AURA` block, and the reason it exists is that its slots are **stable**: every 1.12 aura getter walks the *compacted* list, so each index shifts the moment an earlier aura drops and nothing can be keyed on it across frames. Two fields: `"aura"` → slot → spell id, `"auraApplications"` → slot → **stacks minus one** (the wire's own encoding; pfUI reads it back as `(apps[slot] or 0) + 1`, so returning `stacks` would show every debuff one stack high). **Slots are reported 1-based** — debuffs 33..48, which both consumers loop literally — over benilla's 0-based wire index. Needed new state: `AuraState::slot`, since the VM's aura list was compacted and had dropped the raw index; filled at both app-side builders. Accepts a token or a raw GUID (pfUI passes `GetDebuffSlotMap(guid)`, DoiteAuras passes `"player"`), folding a guid back through `token_for_guid`. Reads the same filtered list every other getter does — hidden-from-aura-bar and tracking auras are already gone, which is what a debuff tracker wants, and the slot keying is unaffected because a dropped aura reads nil at its slot rather than shifting its neighbours. `GetSpellRecField(spellID, field)` is **partial on purpose**: `name` and `rank` are answered, `stackAmount`/`manaCost`/`spellIconID` are **nil rather than a plausible zero** — this client reaches no other column of that row, and a fabricated `manaCost` of 0 reads as "free", which is exactly the test DoiteAuras' Clearcasting rule turns on. `spellIconID` is not derivable at all: the icon is carried as an MPQ path, not as the numeric id that names it. With all three in place `GetNampowerVersion` moves 4.0.0 → **4.1.3**, which is the gate DoiteAuras gates on — bumped only *after* the machinery existed, per that constant's own standing rule not to claim what is absent. Measured: DoiteAuras goes from refusing to open to **0 load / 0 session errors**; pfUI's `libs/libdebuff.lua` ("GetUnitField Edition") stops falling back to manual slot shifting |
| nampower's six spellbook/duration verbs | **built** | `GetSpellNameAndRankForId(id)`, `GetSpellIdForName(name)`, `GetSpellSlotTypeIdForName(name)` → `slot, bookType`, `IsPassiveSpell(index, bookType)`, `GetSpellDuration(id[, ignoreModifiers])` → ms, and `GetPlayerAuraDuration(auraSlot)` → `spellID, durationMs, expirationTimeMs` (`script/compat/nampower.rs`). Signatures are **not inferred**: `SuperCleveRoidMacros/NampowerAPI.lua` is a shipped, documented wrapper over this whole surface and states each one's arguments, returns and units, which is what these were built against. Why they matter beyond a missing-global warning: DoiteAuras takes each as a *fast path* and otherwise falls back to a 200-slot `GetSpellName` scan **per lookup, per tracked aura, per condition evaluation**. None is expressible in 1.12: that client walks a book by index and reads a name, but has no id for what it finds and no way back from a name to either, and it exposes a running aura's remaining time (`GetPlayerBuffTimeLeft`) but no way to ask a spell how long its aura lasts *before* casting it. The two name→X verbs answer the **highest rank known**, as `CastSpellByName` does. **The two slot conventions deliberately disagree**: `GetUnitField` is 1-based (debuffs 33..48) and `GetPlayerAuraDuration` is raw 0-based (0..31 buffs, 32..47 debuffs) — each is what its own consumers loop over, and matching them to each other would break both. `GetSpellDuration` reads `SpellDuration.dbc` through the same `ui_cast_events::aura_duration_ms` that answers nampower's `SPELL_START_*` `arg7`, so the event and the query cannot disagree; it keeps upstream's three-way answer (nil for no such spell, 0 for a spell whose length this client will not state, ms otherwise) because a consumer treats 0 as absent and falls back, while a number it trusts and draws as a timer. `ignoreModifiers` is accepted and ignored: it asks for the base duration, and the base is all this client has (`spell/mods.rs` stores the server's `SPELLMOD_DURATION` cells but has no reader) |
| nampower `GetSpellIconTexture` / `GetItemSpell` / `IsSpellInRange` / `IsSpellUsable` / `GetAmmo` | **built** — this row replaces the `todo` it was written as | The last five of DoiteAuras' eleven probes, so all eleven now answer. `IsSpellUsable(id|name)` -> `usable, oom` (**two numbers, 1/0 either side** — `0` is what the DLL's own callers switch on — `AlternativeClassicActionBars/Button.lua:1907` writes `elseif usable and usable ~= 0 then`, a line nobody writes against a function answering 1/nil, and `SuperCleveRoidMacros/Core.lua:1035` labels its own branch "IsSpellUsable returned 0 = wrong stance/form"; a nil first return is DoiteAuras' `_SafeSpellUsable` discarding the verdict and walking a fallback chain that ends at "treat as usable", which lit every Usable-mode aura on cooldown alone) and `IsSpellInRange(id|name[, unit])` read a live per-spell map `ui_action::state` pushes over the player's **whole book**, computed by the reference's own usable walk (`0x6e3d60`) and range verdict (`0x4e56f0`) — the same computation the action bar greys its buttons with, so a spell on a bar and the same spell asked for here cannot disagree. That feed is the reason these are not a forward of `IsUsableAction`, which is keyed by *action-bar slot*: a spell the player knows but has not placed on a bar has no slot to ask through. Swept at ~10 Hz (a cooldown-generation change jumps the queue) because a book is ~150 spells and the walk reads equipment and reagents per spell. Range is measured against the **current target**, as the bar's own light is, so naming any other unit answers nil rather than quoting the target's distance under another unit's name. `IsSpellUsable`'s absence was the one with teeth: DoiteAuras' `_SafeSpellUsable` returns `1, 0` without it, so every usability condition passed and an aura gated on one showed **always**. `GetSpellIconTexture(spellIconID)` needed the pair's other half built first — `SpellDisplay` now keeps `icon_id` beside the path it resolves to, and the catalog keeps `SpellIcon.dbc` itself, so `GetSpellRecField(id, "spellIconID")` answers a real row id and this resolves it back (verified end to end: spell 6673 -> icon 456 -> `Interface\Icons\Ability_Warrior_BattleShout`). `GetItemSpell(itemID)` answers the **Use:** spell only (wire triggers 0 and 5), never an equip or proc one, or every stat trinket would read as an activatable. `GetAmmo()` is the doll's slot 0, whose count the app already sums across quivers for the low-ammo alert. Signatures throughout are **not inferred**: `SuperCleveRoidMacros/NampowerAPI.lua` is a shipped wrapper documenting each one's arguments, returns and units |
| `SetPortraitToTexture(region, path)` — the region form, and a nil path | **built** | It took only a texture *name* string, because both stock callers pass one (`ContainerFrame.lua:419`, `MailFrame.lua:174`) and this file's own comment recorded the object form as "untraced". OctoWoW's shop settled it: `Turtle_ShopUI.lua:893` passes the region and works on the real client. Refusing it raised **inside the shop's entry loop**, which aborted after the first card — and because the page count is written *before* that loop, the window read "Page 1/2" with one item and seven empty cells, which is the whole of the "can't see half the items" report. A nil path now clears rather than raising on argument #2: the same caller takes its texture from `GetItemInfo`, which answers nothing for an item the client has not cached |
| `OnHyperlinkEnter` / `OnHyperlinkLeave` | **built** | Fired by `pointer::update_hyperlink_hover` off the same rasterized link spans the click path reads, so a hover and a click can never disagree about where a link is. Not 1.12's — that client routes a link only on release (`OnHyperlinkClick`) — but TurtleWoW's adds them, and `SetScript` used to *raise* on the name under the standing rule that an accepted handler nothing fires is worse than a refused one. `ChatSuey-ItemLinkHover` is two handlers and nothing else, so the raise took the addon with it. The span is keyed by its markup, not its rect: a chat frame scrolls its lines under a still cursor, and re-entering the same link at a new y is not a new hover |
| A `<Script file=>` naming itself from the install root | **fixed** | Joining the value onto the including document's directory is benilla's own deviation (the reference uses it verbatim), written on the premise that nothing exists at the raw path. An addon's own `Interface\AddOns\<Name>\…` is exactly where that premise fails: the join doubled it into `Interface/AddOns/X/Interface/AddOns/X/…`. RoleplayingHelper writes all 22 of its locale files that way, so its entire word list was empty. A root-relative value that the provider can answer verbatim now wins; everything else still joins |
| The auction class tree at VM setup | **fixed** | `GetAuctionItemClasses`/`SubClasses` are fed by `feed_auction`, whose own comment notes the stock `AuctionFrameBrowse_OnLoad` reads them as the addon loads — but a system's first run is a frame *after* the addons, and an addon reading them at **file scope** is already past. Seeded in `lifecycle` beside `C_CreatureInfo`, which is there for the same reason. Tmog is the casualty: `Localization.lua` builds its whole locale table out of `GetAuctionItemSubClasses(1)`/`(2)`, so empty answers left every key nil and the next file died on `[L["Leather"]] = 1` — "table index is nil" — taking the addon with it, which is why `TmogTooltip` was nil on every hover afterwards |
| A tooltip for the player's **own** character | **reverted** — the ask was the unit frame, not the body | Built, then removed the same day: the request was for pfUI's *unit frame*, and 1.12's own behaviour on the 3D body (no tooltip, because your body is not a selectable pick) is the right one. `Hovered` is back to its original shape, so the self pick, the slot and the tooltip fallback are all gone. The unit-frame half is an addon patch, not a client change: upstream pfUI sets no `OnEnter` on its unit frames and never calls `GameTooltip:SetUnit` anywhere, so no pfUI unit frame has ever shown one — `pfUI.uf.OnEnter`/`OnLeave` now do what stock `UnitFrame_OnEnter` does, taking the unit from the frame's own label/id pair |
| `PlayerModel:SetUnit(<creature display id>)` | **built** | 1.12's `SetUnit` takes a unit token; a **number** is the realm's extension, meaning a `CreatureDisplayInfo` id. OctoWoW's shop draws every mount, companion and illusion card with it (`model:SetUnit(entry.modelid)`), and dropping the argument left those tabs showing empty cards while the texture-backed ones — skins, gameplay, miscellaneous — drew fine, which is exactly the split reported. **The skins load through the asset server, not inline.** The first cut resolved them with `WorldAssets::sprite_texture`, which locks the MPQ chain and decodes the BLP *on the calling thread* — and every UI path's calling thread is the main one. Measured at 6–10 ms per skin, a mounts tab of eight displays at up to three skins each spent a quarter of a second of main thread inside one frame, with the GPU idle at 3.9 ms through it: the client stopped dead while every meter reported a healthy 95 fps either side of it. The world's own `resolve_skin` always loaded these asynchronously; this now does the same, and a skin landing a frame late is what the reference does anyway. `WOW_SPRITE_TRACE=1` names any decode costing 2 ms or more, which is how this was found. The id resolves through a `CreatureDisplayInfo` → `CreatureModelData` map installed on the VM **with the display's three skin variations beside the path** — a creature M2 names no texture for its skin slots, so the first cut of this drew every mount and companion as a white silhouette; the skins now ride `ModelState` → `QuadContent::ModelPane` → `TileRequest` into `build_tile`, which applies the same rule the world path does (`entities::display::resolve_skin`): the batch's own texture when it names one, else the display's variation for its slot. The map (owned, not borrowed: the probe outlives the system run that builds it) and lands in the same `path` slot `SetModel` writes, through the same `set_file` + implicit-rect steps, so the loader, booth and camera are untouched. It returns before the dress-up redress, which would otherwise overwrite the creature with the player's own body. The fourth tab, Fashion, is a different path — `SetUnit("player")` + `TryOn`, gated on `GetItemInfo` answering an equip slot, which fills asynchronously after the scan tooltip's query round-trips |
| The dynamic unit-pane pool, 8 → 24 | **fixed** | `portrait::UNIT_PANE_SLOTS` sizes the pool of booths a `PlayerModel:SetUnit(<token>)` pane can claim. At 8 it covered unit-frame portraits and nothing else — Tmog browses transmog with a page of **15** `DressUpModel` cells (`Tmog.itemsPerPage`) plus its own full-body pane, so its grid drew a few models and then a page of empty squares. The engine said so plainly once per session and it was in the log the whole time: *"all 8 dynamic unit-pane booths are taken — a further PlayerModel:SetUnit pane draws nothing until one frees"*. Confirmed against the reference client side by side: there every cell holds a little dwarf wearing the item. The ceiling is the `RenderLayers` word (base 29, so 34 is the most that fits, and the existing assert holds the line); an unclaimed slot costs its render target and no per-frame work, since the booths are spawned inactive — 24 × 256² ≈ 12 MB of VRAM for grids that fill |
| A persistent item cache (`item_persist.rs`), the reference's `itemcache.wdb` | **built** | The reference writes every `SMSG_ITEM_QUERY_SINGLE_RESPONSE` to disk and reads it back at login, so `GetItemInfo` answers a known item **immediately**; benilla re-asked the server every session. One missing file, three symptoms that looked unrelated: OctoWoW's shop draws an icon from `GetItemInfo` (cold → the frame with no icon); its model cards branch on the same call (`elseif loc and loc ~= ""`), so an uncached item runs **neither** branch and the pane keeps the previous category's model — the Fashion tab showing companions; and Tmog queues a page of item ids and spins in an `OnUpdate` until every one answers, calling `EnableMouse(false)` on every preview button and re-showing its "Loading" overlay **each frame** while it waits (`Tmog.lua:1446-1481`), which on a cold cache reads exactly as the window flashing and going unresponsive. Measured first, not guessed: `WOW_UI_HANDLERS` showed 75–170 fps and 0.3–2.6 ms/f of Lua with Tmog open, and the flash tracer found **no** frame toggling — so it was never a renderer or a handler storm. Shaped on `name_persist.rs` (benilla's `creaturecache.wdb`): realm-scoped under `benilla-config/cache/` because the install is read-only and another realm may hold a different template under the same entry, written on a 10 s debounce and again at exit. The record is the parsed `ItemInfo` as JSON, not the reference's raw response block — the wire reader is the only parser, so re-encoding by hand would be a second copy of 52 fields free to drift from it. Both systems run in `Last`: in `Update` they added 78 undeclared orders against everything that reads `Items`, and neither is frame-critical |
| Per-pane dressing rooms | **built** (the state half; the booth half is the `todo` below) | `DressUpIntent` now carries **the pane it was called on**, and `ui_dressup` keeps a `DressUpRoom` per pane instead of one shared one. 1.12 has exactly one `DressUpModel`, so a single room was the whole model; Tmog draws a page of **15** preview cells (`Tmog.itemsPerPage`) and OctoWoW's shop a Fashion tab of them, and every one of their try-ons landed in the same room. The room's close rule changed with it: it used to read the two stock *windows* by name (`DressUpFrame`, `AuctionDressUpFrame`), which is the right test for the stock panes — each lives inside one — but an addon's pane is inside neither, so the rule closed its room on every frame it was being filled. **That fill-and-wipe fight, sixty times a second, is what made both windows flash.** Asking the pane's own visibility covers the stock panes identically (they are children of those windows) and ends the fight. Each open room now resolves to its own look, published per pane for the booth work below |
| A page of previews still shows one character | todo, and the last piece | With the rooms split, each pane has its *own* look — but a pooled unit-pane booth still **mirrors the live player's spawned tree** (`DressedLook`'s queries over the unit's children) rather than assembling a dressed one, so fifteen panes render fifteen copies of whatever the player is actually wearing. The dress-up booth knows how to assemble a look from scratch (`build_dressup_preview` → `DressUpBake` → `sync_dressup_booth`), but that path is built for **one** booth: a single `DressUpBake` resource, `Local` bake state keyed to nothing, and a hard-wired `DRESSUP_SLOT`. Finishing it means making the bake per pane, giving `sync_dressup_booth` per-slot state so it can write into a pane's claimed pooled slot, and skipping the mirror for slots that have a look. It is real renderer work — fifteen character assemblies, each with its own skin composite and item displays — and it can regress the paper doll, the inspect pane, the glue screens and the pooled portraits, all of which share that machinery, so it wants its own pass rather than a tired one |
| `Model:SetPosition`'s first argument is **depth**, not a screen offset | todo, root cause confirmed | The shop's mount cards draw far too close and cropped where the reference shows the whole mount with room around it. `SetPosition(a, b, c)` is stored verbatim and `ui_models` then reads `a`/`b` as a *screen* offset and `c` as depth. The convention is the other way round and three addons agree on it: the shop writes `SetPosition(entry.posz, entry.posx, entry.posy)`, Tmog writes `SetPosition(Z, X, Y)` from variables it names, and — the decisive one — Tmog's **mouse-wheel** handler changes only the first component (`Z = Z + 1`), which is zoom. So the first argument moves the model along the view axis and must change its apparent size; benilla shifts it sideways instead and never scales. Fixing it is two parts: the axis mapping, and making depth actually scale, which the orthographic leg (`camera: None`, every shipped pane) does not do at all. The second part needs the reference's own distance constants measured, not guessed — a half fix that only swaps the axes would shove every card sideways by its zoom |
| `GetActiveLevel` / `GetAvailableLevel` | **built** | 1.12's own greeting-row getters, which stock `QuestFrame.lua` prints beside each title. The level already rides the wire beside the title (`QuestOption::level`) and was parsed and then dropped, so both globals were simply absent — and a missing global is a **raise**, not a nil read. `_LazyPig` calls `GetActiveLevel` for every row of a quest giver's greeting list, so opening one spammed the error through `xpcall` and left the gossip window misbehaving, which is the "messed up quest ui" report. An index past the list answers **0, never nil**: the caller concatenates it straight into a string, so a nil would raise exactly the way the missing global did |
| `ClassicAPI_ToggleUnitMenu` opened nothing | **fixed** | Its initialiser passed `UIDROPDOWNMENU_OPEN_MENU` to `UnitPopup_ShowMenu`, which **indexes** its first argument — and in 1.12 that global holds a frame *name string*, which is why every stock initialiser wanting the frame writes `getglobal(UIDROPDOWNMENU_INIT_MENU)`. It raised at `UnitPopup.lua:136`, so right-clicking any pfUI unit frame did nothing at all. The closure already had the frame |
| `GameTooltip:SetUnitAura` | **built** | Raised on **every buff hover**: pfUI's raid and group frames tooltip each buff icon through it (`api/unitframes.lua:67`), so it repeated for as long as the pointer moved over a frame. The modern spelling of 1.12's own `SetUnitBuff`/`SetUnitDebuff` pair, choosing the list by its `filter` argument rather than by the verb's name, and forwarding through the same method table so those two stay the single implementation — a rename, not a second mechanism. `HARMFUL` **as a substring** selects debuffs (so the composite spellings a raid frame composes, `"HARMFUL|RAID"` and friends, land on the right list where an equality test would silently answer with a buff); everything else, an absent filter included, is helpful, which is modern's own default. Note it is not in `docs/classic-api-functions.md`'s GameTooltip list, so it is either newer than that capture or the list is partial; built anyway because the mapping onto two existing verbs is exact and the cost of leaving it was a raise per hover |
| `GameTooltip:SetHyperlinkCompareItem` | **built** | 12 raises in one session, from pfUI's equipment-compare tooltips (`modules/eqcompare.lua:21,24,72`). Not 1.12 — it is in ClassicAPI's surface, so the same family as `UnitSpellHaste` and `C_ChatBubbles`. The earlier note here guessed at a shim (`GetItemInfo`'s `itemEquipLoc` → `GetInventorySlotInfo` → `SetInventoryItem`) and called the equip-location table "real work" — but **that table already existed**: `tooltip_item/mod.rs`'s `equip_slots_for` was written for 1.12's own `SetMerchantCompareItem`/`SetAuctionCompareItem`, and its two-seat rows (finger → 11,12; trinket → 13,14; one-hand → 16,17) are exactly what `index` is for. So the verb is `compare_against_worn` — the same shopping-tooltip body, the same `CURRENTLY_EQUIPPED` latch — reached from a link rather than a list row, registered in `compat/classic_api/tooltip.rs`. `index` is 1-based over the *candidate* slots, so an empty second seat is not a candidate and index 2 answers nothing. Arguments 3 and 4 (`shift`, `comparisonTooltip`) are accepted and ignored: that module has already made the shift decision before calling (its merchant path passes `1` with no key held) and does its own `SetOwner`/`SetPoint` for the anchoring |
| SuperWoW's `LootSparkle` sparkled nothing | **fixed** — the decision was right, the switch feeding it was never on | Reported from play: *"Loot sparkle not working on a mining ore I'm looking at"*, with the unit arm visibly working on lootable mobs — which is the shape of the bug, since only the GameObject arm reads the switch. `LootSparkleMode` derived `Default`, so it booted `false` while its row registered `"1"`. A boot fires `CvarChanged` only for rows `config.toml` actually carries, and writing `"1"` over a value already `"1"` is a no-op that fires nothing either, so **nothing could ever tell the resource its real default** — not the boot, not the player toggling it. `vplates.rs`'s `VPlateMode::default` carries that warning in as many words, from `NameplateOcclusion` shipping inert the same way, and this is the same mistake one feature later. Fixed with a hand-written `Default` and the twin test `the_loot_sparkle_default_agrees_with_its_registered_cvar`, which reads the registered row rather than restating it. Swept the rest: of the 32 resources a `CvarChanged` observer writes, 6 derive `Default` (`AssistAttack`, `AuraCastFeed`, `AutoSelfCast`, `BlockTrades`, `FpsJournalSetting`, `GuildMemberNotify`) and **every one of their rows registers `"0"`**, so `LootSparkle` was the only one of this shape |
| `PlayerModel:SetUnit` tracked the token instead of holding the unit | **fixed** | unitscan's alert reads `SetUnit'target'` on the rare it just found by name, and the addon restores the player's own target on the next line — so a pane that re-resolved `"target"` per paint showed the card for one frame and then emptied. Reported the moment the by-name targeting stopped leaving the target on the rare: *"unitscan is not targetting anymore, very nice, but now it only shows the 3d model when I do target"*. The reference resolves the token in `SetUnit`'s own rebuild worker (`0x505b50`, the one `RefreshUnit` also runs) and nothing re-resolves it per paint — which is why FrameXML re-issues `SetUnit` from `PaperDollFrame_OnShow` and on `UNIT_MODEL_CHANGED`, and why pfUI can detect a portrait change with **no event at all** by pinning a scratch pane and comparing `GetModel` against the shown one (`api/unitframes.lua:2069`), a test that only says anything if a pane holds what it was given. `ModelState::unit_guid` is that pin, resolved at the call and read by one helper (`Model::unit_pane_subject`) for both the paint gate and the extract. A pane seated **before** its unit streamed in keeps re-reading its token, since our subject arrives asynchronously where the reference's is already in the object manager; `RefreshUnit` re-pins, as its worker does. Test: `a_unit_pane_keeps_the_unit_it_was_given_when_the_token_moves_on`. Still true and still not built: `GetModel()` answers nil on a unit pane here, so pfUI's eventless detection leg can never fire — its event leg does, and that is what draws its portraits |
| An item tooltip's rebuild was silent, so an addon's lines lasted one refresh | **fixed** | Reported from play with a video: hovering a bag item draws the enhanced tooltip — MasterTradeSkills' recipe block, AdvancedTradeSkillWindow2's `Bags/Bank/Total` — for about nine frames of sixty, and then the plate reverts to the bare one and stays bare while the cursor sits still. The loop behind it is stock: `ContainerFrameItemButton_OnUpdate` re-enters `..._OnEnter` every `TOOLTIP_UPDATE_TIME` (`ContainerFrame.lua:693` in the player's own `patch-4.mpq`, and pfUI's bag slots are `ContainerFrameItemButtonTemplate`, so they run it too), and each turn is `SetOwner` + `SetBagItem` — a clear that wipes every line an addon appended. What puts them back in the reference is a **hide/show pair**: the `SetOwner` binding hides the plate before it even reads the owner argument (`0x531179` zeroes the content gate at `+0xd0`, `0x531183` calls `[vtable+0x84]` = `0x530a60`, which is the `SetOwner(NULL)` core plus the base hide `0x76ad50`), and the content `Set*` re-shows it through the tooltip's own Show override (`0x530a80`), so every rebuild raises `OnHide` then `OnShow`. Ours cleared in place, and the base show early-outs on an already-visible frame (`0x76ae3b`), so the plate never hid and the `OnShow` never came. `LibItemTooltip-1.0` — the tooltip contract of MasterTradeSkills and Gromissingcrafts — hangs entirely on a scratch child frame of `GameTooltip` listening for `OnShow`, which is why exactly those two addons' lines vanished while pfUI's `ItemID` and sell-price lines, hooked on the `Set*` methods themselves, survived every refresh. All addresses read off the player's own `WoW.exe` |
| The object sparkle was armed but buried inside the object | **fixed** — the placement is ours | *"ore vein is still not sparkling"*, after the switch fix. Reproduced offline in the `fxview` GameObject lane (`WOW_CAPTURE=fxview WOW_FX_GO=310 WOW_FX_GO_TYPE=3`, a copper mining node): the gate fires, `attach_spell_fx` spawns the instance (`kit spawn … Particles\LootFX.mdl`), and `WOW_PARTICLE_CENSUS` lists all four of `LootFX`'s emitters at the node's own position, live and ungated — while the captured frame is **byte-identical** to one taken with the sparkle gated off. The attach cascade's last rung is the host's origin, which for a unit is right (`0x13` is attachment 19, Base, the ground point under its feet, and this is a ground twinkle); a 1.12 **GameObject** model authors no attachment points at all (`copper_Miningnode_01.m2`: 0), so the effect sat at the node's pivot, inside the rock — that model's own vertices run y ∈ [-3.83, +2.73]. A host with no attachment points now seats the effect at the top centre of its own box, and the capture differs; the same sparkle on a peacebloom, whose model is small, already showed at the pivot. The placement is ours and no more: SuperWoW publishes no source and the reference has no object arm to copy. It is also **subtle by design** — `SpellVisualEffectName` row 14 scales 1.0 and `Particles\LootFX.m2` is four emitters of 0.06–0.14 yd particles with ~0.9 yd of reach — so it reads as a few twinkles over the node rather than a beacon |
| A frame left in saved variables came back as a bag of its fields | **fixed** | `attempt to call method 'AddMessage' (a nil value)` at `Decursive.lua:1393`, every login. Decursive keeps its output window in its own saved table (`Dcr_OutputWindow = DEFAULT_CHAT_FRAME`) and guards the reload with `if Dcr_Saved.Dcr_OutputWindow == nil or not ...` (`:1245`) — which a non-nil **data** table passes. Our writer walked the frame like any other table and wrote ChatFrame1's own fields (`buttonSide`, `channelList`, `editBox`, …), doubling the file (2217 bytes against his real client's 1108) and losing every method. The reference tests the value's `T[0]` identity first — `lua_rawgeti(v, 0)` then `lua_touserdata` at `0x704613`-`0x704628`, the lightuserdata `0x701bd0` wrote — and never walks a widget: a **named** one writes as its bare global name, a Lua expression, so the reloaded chunk's own lookup hands the live object back, and an anonymous one as `nil --[[ unnamed object ]]` (`0x872e0c`). His own real-client file is the proof: `["Dcr_OutputWindow"] = ChatFrame1,`. Deviation: a name that is no Lua identifier writes as an anonymous object, where the reference writes it raw (`%s`) and can leave a file that will not parse. Tests: `a_saved_frame_comes_back_as_the_frame_not_a_copy_of_its_fields`, `an_anonymous_frame_saves_as_the_references_unnamed_object` |
| `SetScript("OnMessageScrollChanged")` raised, aborting the builder around it | **fixed** | WIM sets it on every window it builds — the history frame at load and then one per correspondent (6 whisper windows in one session of his log, each `WIM_msgFrame<Name>ScrollingMessageFrame`) — so refusing the name by raise killed the rest of that builder function every time, not just the handler. It was on the deliberate "real 1.12 kinds nothing fires, so raise rather than silently accept" list (`object/events_regions.rs`), which is the right rule and the wrong side of it here: the slot now **fires**, from the ScrollingMessageFrame's own scroll verbs when a scroll actually moves the view (`messageframe::scrolling::scroll`), which is what a chat addon hangs its scroll-down arrow on. A scroll refused at either end moves nothing and says nothing; whether the reference also fires one there is untraced. Test: `a_scroll_that_moves_the_view_fires_the_frames_scroll_script`, and the raise list's own test keeps its rule (`the_unfired_script_kinds_still_raise_rather_than_silently_accepting`) |
| nampower's equipment and item-cache getters (`GetEquippedItem`, `GetEquippedItems`, `GetItemLevel`, `GetItemStats`, `GetItemStatsField`) | **built** | *"then we gotta fix bettercharacterpanel, that one is driving me nuts"*. BetterCharacterPanel is built on all five: `GetEquippedItem` was 8 raises in one session (`BetterCharacterPanel-lib.lua:93`, `:193`, `-paperdoll.lua:179`) and the other four failed inside the addon's own `pcall`s, so the panel's item-level column, its quality colours, its missing-enchant warning and its two-hand test were all dead at once. DoiteAuras reads the same getter in six places. **The spec is the installed `nampower.dll`'s own string pool, not inference**: its usage strings give the signatures (`GetEquippedItem(unitStr, slot) or GetEquippedItem(guid, slot)`), its validation message **"Slot must be a number between 1 and 19"** gives the band — 1.12's own `GetInventoryItemLink` numbering, so `NampowerAPI.lua`'s `slot - 1` in `IsItemInSlot` is that shim's bug and not the contract — and the key names are its pooled strings in order: `itemId`, `permanentEnchantId`, `tempEnchantId`, `randomPropertiesId`, `stackCount`, `duration`, `spellChargesRemaining`, `flags`, `durability`, `maxDurability`, `tempEnchantmentTimeLeftMs`, `tempEnchantmentCharges` for an item, and `class`/`subclass`/`displayInfoID`/`quality`/`buyPrice`/`sellPrice`/`itemLevel`/… for a cache row. Its miss, **"Item not found in DBCache"**, is a raise, which is why the addon `pcall`s exactly these three and calls `GetEquippedItem` bare — ours raises the same string and records the template ask, so the call after the query's answer succeeds. `itemLevel` is the field 1.12 cannot reach at all: `GetItemInfo`'s fourth value is the *required* level (`0x48e070` pushes nine values; later clients are the ones that insert `itemLevel` at 4), so the item-level column had no possible source before this. Left absent rather than guessed: `duration` (the descriptor's seconds, where this client holds a display countdown in ms), the `resistances` array (six scalars here, index base in nampower's table untraced), the five-slot `spell*` block, and `ammoType`/`rangedModRange`/`languageID`/`pageMaterial`/`material`/`sheatheType`/`area`/`bagFamily`/`bonusStat`/`bonusAmount` — nothing installed reads any of them. An inspected unit answers from `PLAYER_VISIBLE_ITEM_*`, which carries the item and its two enchant slots and nothing else; nampower's own limit there is the same ("Cannot inspect unit"). Tests: `the_character_panels_four_item_reads_all_answer`, `an_uncached_item_raises_the_dlls_own_miss_and_asks_for_the_row`, `the_slot_band_is_the_dlls_own_one_to_nineteen` |

## The client's own patches, read off `WoW.exe` — all 39 hook sites accounted for

The realm patches its client, and it leaves the patches **in PE sections it names after them**. The
launcher keeps that file current (it replaced it on 2026-10-23), so this is a first-class source
rather than a last resort: scan `.text` for a `jmp`/`call` whose target lands in one of those
sections and you have every entry point. There were 39, in two sections. Recipe and worked example:
`benilla-octo-exe-patches-are-readable` (the project memory) and
`FIELD_PLAYER_QUEST_LOG_21_1`'s doc comment.

`.octoql` (10 sites, VA `0xd26000`) is **one feature**: the extended quest log. Nine of the ten are
register shims calling one eight-instruction routine; the tenth detours
`GetNumQuestLogEntries`. Ported — `PLAYER_QUEST_LOG_SLOTS` is 25 and
`player_quest_log_field` holds both blocks.

`.tdata` (29 sites, VA `0xd06000`) is TurtleWoW's loader patch set. Its strings name it:
`twloader.dll`, `HARDCORE`, `GetSelectedChallengeModes`.

| Hook(s) | What the patch does | Status |
|---|---|---|
| `0x515c14` | a unit token spelled `0x` + 16 hex digits resolves as a raw GUID (parser at `0xd06650`, uppercase only; the `"Unknown unit name: %s"` arm is what it jumps ahead of) | **had the grammar, had the spelling wrong — fixed.** `unit::guid_token` wrote 16 lowercase digits and no prefix. Same number, wrong string: every addon that decides "is this a GUID" with `string.sub(g, 1, 2) == "0x"` (BigWigs `MageTools.lua:963`) read ours as a unit *name*, and every `sub(3, …)` field read came out two characters off. It now writes `0x` + 16 upper-case digits, the form the formatter at `0xd06500` lays down and AI_VoiceOver's own `format("0x%04X%06X%06X", …)` mints. Carried by `UNIT_CASTEVENT` and the aura events, so it was wrong where it mattered most; both spellings and either case are accepted on the way in |
| `0x51601b` | `UnitExists(unit)` returns the GUID as a second value | done |
| `0x51962e`, `0x519703` / `0x5199cd`, `0x519aec`, `0x519b14` | `UnitBuff` / `UnitDebuff` append the aura's spell id | done (`script/aura/mod.rs`) |
| `0x4e9223`, `0x4e924e`, `0x4e926e` | `GetLootMethod` appends the master looter's roster index (helper `0xd06720` scans the party/raid table at `0xb712a8` for the GUID at `0xbc7608`) | done (`PartyState::master_looter`) |
| `0x48bafd` | `CheckInteractDistance` type **4** compares against the float at `0xd06868`, which is `1600.0` | **fixed**: `INTERACT_DIST_SQ[3]` was stock 1.12's `900.0` (30 yd), now 40 yd |
| `0x49f7aa`, `0x49b193` | chat type `0x5E` is `CHAT_MSG_HARDCORE` | done |
| `0x5aad29` | appends the challenge mask to `CMSG_CHAR_CREATE` | done (`messages::client::char_create`) |
| `0x46abc4`, `0x46acf4` | registers / unregisters `GetSelectedChallengeModes` and `SetSelectedChallengeModes` as Lua globals (table at `0xd062a8`, registrar `0x704120`) | **nothing to do, and worth knowing why**: the realm's own `GlueXML/ChallengeList.lua:15-23` defines both in pure Lua `if type(…) ~= "function"`, for exactly our case. Its header says so. We already read the mask it sets |
| `0x5176d0`, `0x517726` / `0x517840`, `0x517886` | `UnitMana` / `UnitManaMax` append a second value read from `[unit+0x110]+0x44` / `+0x5c`, gated on a byte global being `0x0B` — on the evidence, a druid's real mana pool while shapeshifted. The `+0x60` hook of each pair exists only to preserve the unit pointer for the `+0xb6`/`+0xa6` one, which checks the first is installed by reading its own `jmp` opcode back | done for the player's own unit when it is a druid (`script/unit/bindings.rs`): the mana slot of `UnitState::powers` behind the active power. The gating byte is a runtime value this static read cannot name, so no other unit carries the second value |
| `0x48e2fe` | `GetItemInfo` appends one number, `[item+0x28]` | read, not ported: the field is unnamed and no addon reads an 11th return |
| `0x4ce715`, `0x4ce75d` | `GetAuctionSellItemInfo` appends a number (`[rec+0x60]`) and a string (`0x52ae00`), with the empty-slot arm padding to the same arity | read, not ported: same — unnamed fields, no consumer |
| `0x4f161a`, `0x4f1986` | `CreateMacro` arg 2 / `EditMacro` arg 3 take a branch when a type test passes, bypassing the stock handling | read, not ported: our `CreateMacro` already takes a numeric icon index (its own usage string's shape), and which *other* type this admits is not decidable from the branch alone |
| `0x505e19` | `Model:SetUnit` accepts a number (`lua_type == 3`) and clears three fields at `[frame+0x3e0/0x3e4/0x3f0]` | read, not ported: a GUID-as-model-unit, which nothing installed calls |
| `0x404100` | `LoadLibraryA("twloader.dll")` + `GetProcAddress("func1")` (helper `0xd06228`) | not applicable: benilla loads no DLLs, and that one is not even in the folder |
| `0x42a341` | raises an internal buffer bound (a global set to the section's own last byte) | not applicable |
| `0x5e8a71` | wraps an assert in `Player_C.cpp` with a GUID format | not applicable |

## Asking the DLLs what they publish — `scripts/dll-surface.py`

The same question for the six injected DLLs, which is harder: every one of them exports a single
`DllMain`/`Load` and registers with the client at runtime, so the export table says nothing.

**They do point at every name they register.** A DLL publishing a Lua function hands the registrar
a `const char*`, so the name is a NUL-delimited string in its data and the image holds a
little-endian pointer to it. Collecting identifier-shaped NUL-delimited strings, converting each to
its virtual address through the section headers, and keeping the ones the file points at is what
makes this usable: on `ClassicAPI.dll` it cuts 2,872 CamelCase candidates to 706. The script then
subtracts `reference/1.12-globals.tsv` (the client's own), Lua 5.0's keywords and standard library,
and benilla's real surface via `dump_globals` — and flags what the addon corpus actually calls.

It is a **candidate list, not a specification**: any pointed-at string survives, so statically
linked libraries contribute theirs (freetype's `BlueValues`, the CRT's `FlsAlloc`). Treat a name as
real when something else agrees — an addon calling it, or the mod's own docs. `UnitXP_SP3.dll` and
`fmod.dll` yield nothing at all, so the technique has a floor as well as a ceiling.

What it found that this file did not already have: **38 names in `nampower.dll` that grom's addons
call**, on top of the families the nampower section above already tracks. Unported, and listed
rather than guessed at — `CancelPlayerAuraSlot`, `CancelPlayerAuraSpellId`, `ChannelStopCastingNextTick`, `CombatLogFlush`, `CustomFileExists`, `EncryptPassword`, `EncryptedServerLogin`, `ExecuteCustomLuaFile`, `ExportFile`,
`CastSpellByNameNoQueue`, `CastSpellNoQueue`, `ChannelStopCastingNextTick`, `CombatLogFlush`,
`CustomFileExists`, `EncryptPassword`, `ExecuteCustomLuaFile`, `FindPlayerItemSlot`, `GetBagItem`,
`GetCastInfo`, `GetCurrentCastingInfo`, `GetItemIconTexture`, `GetItemIdCooldown`,
`GetSpellModifiers`, `GetSpellRangeData`, `GetTrinketCooldown`, `GetTrinkets`, `GetUnitData`,
`IsAuraHidden`, `LearnTalentRank`, `PlayerIsRooted`, `PlayerIsSwimming`, `QueueScript`,
`QueueSpellByName`, `UseItemIdOrName`, `WriteCustomFile`, the six `NP_EnableUnitEvents*` CVars, and
the events `SPELL_FAILED_SELF`, `SPELL_QUEUE_EVENT`, `UNIT_DIED`, `UNIT_HEALTH_GUID`. A name being
called is not proof an addon needs it — most sit behind an `if GetTrinkets then` — so the next step
is reading each call site, not implementing the list.

## The registration table — a complete list, where the pointer filter gives a candidate list

`scripts/dll-surface.py` above answers "what might this DLL publish". For `nampower.dll` there is a
**better** question available, and it has an exact answer: the names it registers sit **contiguously
in the string pool, in registration order, bracketed by the DLL's own log lines**.

```
$ strings -a -t x nampower.dll | awk '{a=strtonum("0x" $1); if (a>=0x7c6a8 && a<=0x7cb50) print}'
  7c6a8 Registering Custom Lua functions
  7c6cc QueueSpellByName
  7c6e0 CastSpellByNameNoQueue
  ...
  7cad0 ExecuteCustomLuaFile
  7cae8 GetQuestLogQuestIds
  7cafc GetQuestDialogQuestId
  7cb14 Registering Glue Lua functions
  7cb34 EncryptPassword
  7cb44 EncryptedServerLogin
```

That is the whole Lua surface: **60 functions plus 2 glue-screen ones**, no inference. Immediately
before it, the same way, is the **event** table (`0x7c198`–`0x7c658`, after the `Added custom event
code:` line): 59 names, from `SPELL_QUEUE_EVENT` to `SPELL_DISPEL_BY_OTHER`. Immediately before
*that*, after `Registering/Loading CVars`, the CVar names.

Why this works where the pointer filter only narrows: a compiler emits one string literal per
`lua_register(L, "<name>", fn)` call and pools them in source order, so a single registration
function's worth of names lands in one contiguous run. The log line that opens the run is the
giveaway — it is the literal immediately before the first name, because it is printed immediately
before the first call. **Look for the log line, then read forward until the strings stop looking
like identifiers.** Nothing else was needed, and it is strictly better evidence than "the image
points at this string": a statically linked library's `BlueValues` cannot land inside the run.

Two other things fall out of the same pool, and both corrected code that was already written:

- **Usage strings are the argument contract.** `strings -a nampower.dll | grep '^Usage:'` returns 44
  of them, each the exact spelling the DLL prints when a call's arguments are wrong — e.g. `Usage:
  GetSpellModifiers(spellId, modifierType) - modifierType: 0=DAMAGE, 1=DURATION, …` enumerates all
  26 modifier constants, and `Usage: GetSpellRangeData(rangeIndex)` says that verb takes a
  `SpellRange.dbc` **row index** and not a spell id, which this file previously had wrong.
- **`GetItemIconTexture` took the wrong argument here, and the usage string is how that was found.**
  `Usage: GetItemIconTexture(displayInfoId)` — an `ItemDisplayInfo` row id, the exact sibling of
  `GetSpellIconTexture(spellIconId)`. Ours resolved an *item* id through the cache to its display id
  first, which is a different function: upstream's addon layer keeps that hop in a wrapper of its
  own (`NampowerAPI.lua:2648` is the pass-through, `:2665` is `GetItemIconTextureByItemId`). Fixed,
  with the test now pinning that an item id answers **nothing**.

Three of the four field-name blocks are in the pool too, in table order, which is how
`GetCastInfo`'s ten fields and the cooldown table's twenty were read without guessing: `castId`,
`spellId`, `guid`, `castType`, `castStartS`, `castEndS`, `castRemainingMs`, `castDurationMs`,
`gcdEndS`, `gcdRemainingMs` at `0xa8854`, then `isOnCooldown` … `isOnGcdCategoryCooldown` at
`0xa88d4`.

## The DLL work list, name by name — `scripts/dll-surface.py`'s output, worked

The script above enumerates what the DLLs publish; this is what came of reading each name's call
sites in grom's own corpus. **The single most useful thing found was not a missing function.**
`SuperCleveRoidMacros/NampowerAPI.lua` is a capability registry: a `VERSION_REQUIREMENTS` table
naming every nampower function with its minimum version, reached through `API.HasFeature`, which
checks the version **and** `_G[name] ~= nil` (`:448-465`). So nothing on this list was *broken*, and
raising `GetNampowerVersion` would not have helped — the only honest way to make one of these live
is to define the global. Read a call site before implementing: the first pass of the script flagged
25 names as "unguarded" that were doc comments and table keys inside that registry, and pfUI's
`GetCastInfo` is its own file-local function (`modules/nameplates.lua:105`), not nampower's.

**Done (22 as of the round that wrote this, and the Built row below is the live count).** `PlayerIsMoving`, `PlayerIsRooted`, `PlayerIsSwimming`, `IsAuraHidden`,
`GetItemIconTexture`, `GetTrinkets`, `FindPlayerItemSlot`, `GetBagItem`, `GetItemIdCooldown`,
`UseItemIdOrName`, `CancelPlayerAuraSpellId`, `CancelPlayerAuraSlot`, `CastSpellNoQueue`,
`CastSpellByNameNoQueue` (nampower), `GetQuestIDForLogIndex`, `GetQuestLinkForLogIndex` (SuperWoW).
Plus the six `NP_EnableUnitEventsX` CVars, registered stored-only. Each has its row in
`reference_surface.rs`'s `allowed_beyond_1_12` saying why 1.12 has no spelling to prefer.

**Already present, counted as missing by the script.** `IsSwimming`, `IsMounted`, `IsIndoors`,
`SpellInfo`, `SetAutoloot`, `GetPlayerBuffID`, `SetMouseoverUnit`, `UnitExists`'s GUID return,
`UnitBuff`/`UnitDebuff`'s aura ids, `GetLootMethod`'s master looter, `UNIT_CASTEVENT`,
`RAW_COMBATLOG`. The script compares against `dump_globals` on a **bare** VM, so a verb installed
later and an *event* (never a global at all) both read as absent. Subtract those before counting.

**The nine file and credential functions — built, on grom's explicit say-so.** They were withheld
for a round and the reason recorded ("the right default for a client that did not have them
yesterday is not to grow them silently"); he said yes to all nine. Both halves of that decision
stay here, because the reasoning is what makes the second half a decision rather than a drift.

| Name | Where it lands |
|---|---|
| `ReadCustomFile`, `ImportFile` | one operation under two names (upstream registers both); the file's **bytes** as a Lua string, so a binary file round-trips |
| `WriteCustomFile`, `ExportFile` | `mode` `"a"`/`"append"` adds, anything else replaces; `ExportFile` has no mode and always replaces. Both answer `1` or nil, so a caller can report a failure the player can fix |
| `CustomFileExists` | `1` or nil, and `is_file` rather than `exists` — a directory of that name is not a file this family can read |
| `ExecuteCustomLuaFile` | loads and runs the chunk at global scope, named `@<filename>` so a traceback points at the player's file. A missing file is nil; a **broken** one raises, because that is the distinction worth the most on a file edited by hand |
| `StartItemExport` | writes the item cache as TSV to `ItemExport.txt`. **Deviation**: upstream's name implies a server sweep; this exports the rows the session already saw. A sweep is a few thousand `CMSG_ITEM_QUERY_SINGLE`s at the realm, which is not something a Lua call should start |
| `EncryptPassword` | the blob, from `benilla-app`'s `credential.rs` |
| `EncryptedServerLogin` | **upstream logs in; this remembers** — see below |

**The fence is app-side, and it is not a `..` scan.** `local_state::custom_file_path` admits one
relative name whose every component is an ordinary name, inside `benilla-config/CustomFiles/`, and
refuses a leaf that is already a **symlink**. The escapes a string check misses, each with its own
rule: an absolute path (`join` *replaces* the base rather than appending), a Windows prefix
(`C:\…`, `\\server\share`), a `..` nested inside a longer path, and a planted symlink — which is
the one that no amount of sanitising the string will catch. nampower writes relative to the
client's working directory, the install root, which is read-only here; a *subdirectory* of the
config folder rather than its root, because a verb that could create `config.toml` or
`autologin.toml` by name would let an addon rewrite the client's own settings. That is a different
power from "keep a file of your own", and it is not the one being granted.

**The credential pair's deviation is forced, not chosen.** Both are registered by nampower under
"Registering *Glue* Lua functions" — the login screen's VM — and this client has **no glue Lua VM
at all**: login, character-select and character-create are Rust (`autologin.rs`'s header sets that
out at length). `EncryptPassword` is a pure function and works the same wherever it is defined.
`EncryptedServerLogin` cannot mean "submit the login form" in the only VM there is, because in it
you are already in the world. What the pair is *for* is a password on disk as a blob rather than as
itself, so it stores the credential for the next login instead: `enabled` on, the plaintext field
**cleared**, the blob kept, and `AutoLogin::effective_password` reads it back at the next refill.

What that protects: an `autologin.toml` or a SavedVariables file read by someone else or pasted into
a forum. The blob is authenticated and keyed on 32 random bytes in a **different file**
(`benilla-config/credential.key`, mode `0600`). What it does not protect: anything running as this
user, which can read the key as easily as the blob — there is no user secret in the chain and there
cannot be, because the point is logging in without typing one. The construction is encrypt-then-MAC
with HMAC-SHA1 as the PRF for both halves, from the two primitives this tree already had; the HMAC
is tested against RFC 2202's own vectors, because a hand-written one still round-trips with itself
when it is wrong.

**Not wire-compatible with nampower's blobs**, and it cannot be: that scheme is undocumented and a
key file generated here would not decrypt one made there whatever the cipher. A blob copied from a
real install answers nil, which the drain reports rather than storing — a stored credential that
cannot be read back is a login box that silently refills empty.

**The tick-box now writes the blob** — asked for explicitly, a round after the machinery landed.
Storing the password in plaintext had been grom's own choice when the alternatives were a keyring
or nothing, so the round that built these two verbs left that path alone and said what switching
it would cost; this is the switch, not a side effect of the port. `AutoLogin::remember` is the one
write path, `migrate_plaintext` upgrades a file written by an older build, and the plaintext field
stays *readable* so that upgrade cannot lock anyone out of their own store.

**It cost grom his stored password once, and that is worth writing down.** While this was being
built, two unit tests ran concurrently: one redirected the config directory through
`BENILLA_HOME`, which is process-wide, and the other stood up `LoginPlugin`, whose `build` now
called `migrate_plaintext`. So his real `autologin.toml` was upgraded against a key file that was
not the one beside it — the plaintext was cleared and the blob it was replaced with does not
decrypt. He has to type the password once more; `remember` then stores it correctly, because a
blob that answers empty does not match and is re-sealed.

Two fixes, and the second is the one that matters: the migration is now `#[cfg(not(test))]`, so a
test cannot write to the player's own config at all; and **`sealed` encrypts and then reads the
blob back, refusing to clear the plaintext unless the round trip holds**. The second would have
prevented it on its own. The general shape of the mistake is the one `credential.rs` already
carries a note about — a scheme that round-trips with *itself* while being wrong — one level up:
here the cipher was right and the *key* was the thing that disagreed, and the only copy of the
password was thrown away before anyone checked.

Two decisions inside it worth naming, because both are places a convenient answer is the wrong
one. **A password that cannot be encrypted is not stored at all** — no fallback to the clear
field: the player cannot see the difference between a box that stored a blob and one that quietly
stored plaintext, so a silent downgrade is worse than a box that visibly did not take. And **a
stale plaintext field beside a blob is cleared rather than encrypted**: `effective_password` never
read it, so encrypting it would promote a password the player has already replaced.

**Everything below this line is the reasoning of earlier rounds, kept rather than deleted.** Each
section records what was missing *then*, what it would have taken, and — where a later round built
it — which of those reasons turned out to be wrong. That is the point of keeping them: three of the
"needs a feed" rows were answerable with data the tree already had, and a list of only the final
answers would hide that the first reading was the expensive mistake.

### The cast feed — `GetCurrentCastingInfo`, `GetCastInfo` and `SPELL_CAST_EVENT`

**Built**, and the reason this pair came first is measurement rather than taste: they are the
most-called nampower functions in grom's corpus (25 and 20 sites outside `NampowerAPI.lua`), and
one of those sites calls `GetCurrentCastingInfo` with **no existence guard at all** —
`local _,_,_,_,_,_,autoattack = GetCurrentCastingInfo()` (`SuperCleveRoidMacros/Core.lua:94`), in
the deferred-stop frame that keeps clearing the target while an autoattack is queued. On a client
without the function that line raises.

What the earlier "needs a feed" row said was true of `PendingCast` and wrong about the client as a
whole: this tree already folds a **cast window per caster** off the same packets (`UnitCastState`
in `ui_cast_events.rs`, behind `C_Spell.UnitCastingInfo`), with a start, an end, a channel bit and
the accumulated pushback. What was genuinely missing was the *caster's own machinery* — the
reference's cast globals — and the GCD, which `spell/cooldowns.rs` has run correctly all along and
never published.

| Piece | Where |
|---|---|
| `SelfCast`, eleven columns: the inflight spell `0xceca88`, the bar's spell `0xceac48`, the auto-repeat key `0xceac30`, four flags, the cast counter, the cast type, the target, and the GCD's start/end on the `GetTime()` clock | `benilla-ui`'s `script/model.rs` + `script/self_cast.rs` |
| The per-tick push, and `SPELL_CAST_EVENT` fired off the same commit | `benilla-app`'s `ui_self_cast.rs`, in `UnitFeed` after the cast-window drain so the two halves of `GetCastInfo`'s table cannot describe different casts |
| `Cooldowns::gcd` — the running global cooldown as one timer | `spell/cooldowns.rs`, the longest running GCD leg, which is the one a player is waiting on; `info` still answers the per-category question every cooldown swirl asks |
| `PendingCast`'s cast counter | `spell/inflight.rs`; the one place every class of commit passes through, which is why it is there and not in the send path |
| The commit rows (`castType`, target, item) | `spell/cast_send.rs`, at the two commits — the plain send and the targeting-cursor click, which is the only arm that produces `TARGETING`/`TARGETING_NON_GCD` |

Three decisions worth having written down, because each had a tempting wrong answer:

- **`GetCastInfo` is nil when nothing is casting, and an instant's GCD does not count.** The
  shortcut is to answer a table whenever the GCD is up, so the consumer's fast path always hits.
  But `API.IsCasting()` *is* `GetCastInfo() ~= nil` (`NampowerAPI.lua:1888`), and `[casting]` is a
  macro conditional players gate abilities on — a table there would make it true for a second and
  a half after every instant. The wrapper's own fallback comment says what to do instead
  ("`GetSpellIdCooldown` … works for instant casts").
- **`castId` means two different numbers under one upstream name.** In `GetCastInfo`'s table it is
  a counter, beside a separate `spellId` column. In `GetCurrentCastingInfo`'s returns it is a
  *spell id*, which is how both of its readers treat it (`Init.lua:89` stores it as
  `castingSpellId`; `Core.lua:5427` hands it to `C_Spell.GetSpellName`). Both are implemented as
  what their own consumers read.
- **`SPELL_CAST_EVENT` fires for commits, not for refusals.** Upstream's `success` column can be
  0; this client's local refusals all funnel through `CastErrors`, which carries a spell id and a
  reason byte and neither a cast type nor a target, so a row from there would invent two of five
  fields. Nothing in the corpus reads the failing branch — `Core.lua:5177` is one
  `if success == 1 then` with no else.

### nampower's cast events — the ten off the one queue

**Built.** All ten ride `ui_cast_events.rs`'s existing `CastEventFeed` rows — the same rows
`UNIT_CASTEVENT` and the cast windows are folded from — with `NpCastColumns` carrying the fields
nampower's shapes want and SuperWoW's word has no place for. One row per packet, folded once, which
is this file's own rule: an addon woken by one of these and then asking a getter must not be able
to get a contradicting answer, and a parallel queue reading the same packets is exactly how that
happens.

`NP_EnableSpellStartEvents` and `NP_EnableSpellGoEvents` are now **live** (they were stored-only),
gating the START and GO pairs; the other five have no switch in the DLL's own CVar table and fire
unconditionally, as upstream's do. Both are written to `"1"` at login by `NampowerAPI.lua:2894-2902`
and by pfUI's `libs/libdebuff.lua:56-88`.

The stored-only rows claimed their shapes wanted "itemId/spellType/corpseOwnerGuid columns this
client does not carry". Two of those three turned out to be a `Spell.dbc` lookup and a guid hop the
item-cooldown path already made:

| Column | Where it comes from |
|---|---|
| `itemId` (`arg1` of START and GO) | the cast item's guid through the same two hops `item_cooldown` makes (the guid index, then `OBJECT_FIELD_ENTRY`), now one shared `item_entry` helper. `SMSG_SPELL_START` carries the guid and `SessionEvent::SpellStart` was dropping it; it carries it now, as the GO's always did |
| `spellType` (`arg8` of START: 0 normal, 1 channel, 2 autorepeat) | the spell's own attributes — `AttributesEx & 0x44` for a channel, the auto-repeat bit for a shot. The wire says nothing about either |
| `channel_ms` (`arg7` of START) | `SpellDuration.dbc`, under exactly the conditions `aura_duration_ms` will answer one at all. Not on the wire: a channeled spell's START carries `cast_time_ms` 0 and the length arrives a round trip later in `MSG_CHANNEL_START` — which is the case pfUI's reader names ("only for true channels like Blizzard where arg6 is 0/nil") |
| `numTargetsHit`/`numTargetsMissed` (`arg6`/`arg7` of GO) | the packet's own two lists, capped at 255 because the server writes both counts as `u8`s |
| `spellResult` (`arg2` of `SPELL_FAILED_SELF`) | the failing `SMSG_CAST_RESULT`'s reason byte — the number 1.12 turns into a red line and discards |
| `corpseOwnerGuid` | **not sent**, and this is the one that really is absent. A trailing nil in Lua is indistinguishable from an absent return, and upstream sends nil for every cast without a corpse target. For the handful that have one the gap is bounded: `read_spell_cast_targets` reads the corpse guid and drops it, and the *owner* is a further hop through that corpse object's `CORPSE_FIELD_OWNER`. Nothing in grom's corpus reads the column |

Two subtleties worth having written down:

- **A channel's START is queued although its wire cast time is 0, and `UNIT_CASTEVENT`'s START is
  still suppressed for it.** Without the row, `SPELL_START_SELF` would never fire for Mind Flay or
  Blizzard; with the word, every cast-tracking addon on this realm would get a SuperWoW START whose
  `arg5` is 0 — a cast bar told to run for no time. The suppression moved from the producer
  (`cast_time_ms > 0`) to the fire, so SuperWoW's word behaves exactly as it did before the row
  existed. An instant is the other zero case, and the wiki's own START/CAST split says its only
  edge is the CAST.
- **The `_SELF`/`_OTHER` split is by caster here, and by *target* for the aura family next door.**
  Neither is a guess: upstream's wording for the aura pair is "casts that land on the active
  player", and for this one pfUI handles both names in a single arm and then reads `arg3` to learn
  the caster — which only makes sense if the name already settled it.

**A gate hole closed on the way past.** `AURA_CAST_ON_SELF`/`_OTHER` were fired through one `&str`
variable, and `reference_ui.rs`'s beyond-1.12 event gate reads the string literal *at the call* — so
it had been blind to that pair for as long as they had existed. Both fire sites are literals now,
with their rows; verified by probe (renaming either row makes the gate name it).

### The bag, modifier and cooldown group — and two more shapes the string pool corrected

**Built: `GetBagItems`, `GetSpellModifiers`, `GetSpellIdCooldown`.** Plus two fixes to verbs that
already existed and had the wrong *shape*, both found the same way as `GetItemIconTexture`'s wrong
argument — by comparing what we answer against the DLL's own string pool.

| Verb | What it needed |
|---|---|
| `GetBagItems()` | every occupied bag slot as `{ [bagIndex] = { [slot] = row } }`. DoiteAuras asks seven times over and walks both levels with `pairs`, reading `itemInfo.itemId` and `itemInfo.stackCount` — it is how that addon answers "do I have this item" without 100 `GetContainerItemInfo` calls per condition evaluation. Empty slots and empty bags are **absent**, because a nil value in a Lua table *is* absence and `pairs` is how both levels are read |
| `GetSpellModifiers(spellId, modifierType)` | `flat, percent, hasModifier`, where `percent` is the **final multiplier** (90 means 90% of the original) — the consumer says so in its own words and multiplies by `percent / 100`. The 26 modifier types come from the DLL's usage string. The fold is `spell/mods.rs`' existing reader, reached through a new `Model::spell_modifier_probe` the lifecycle **reinstalls** whenever the wire moves the tables: a VM-side reimplementation of a four-gate 64-bit fold would be free to drift from the mana cost the action bar greys a button on |
| `GetSpellIdCooldown(spellId)` | the twenty-key cooldown table, from a new `Cooldowns::legs` — `info`'s three legs kept apart, same walk and same arms, so the folded number a swirl draws and the legs an addon reads cannot describe different timers. Fed beside the folded triple by the spellbook, the pet book and the bag feeds |

**`GetBagItem`'s row had the wrong key names.** It answered `bag`, `slot`, `count`, `texture`,
`quality`, `link`, `locked` — this client's own `GetContainerItemInfo` spellings. nampower's row is
`itemId, permanentEnchantId, tempEnchantId, randomPropertiesId, stackCount, duration,
spellChargesRemaining, flags, durability, maxDurability, tempEnchantmentTimeLeftMs,
tempEnchantmentCharges`, plus `bagIndex`/`slotIndex` — contiguous at `0xa8a68`, and the same block
`GetEquippedItem` already used. So a caller reading `.stackCount` got nil and no error. Now one
`bag_slot_table` serves `GetBagItem` and `GetBagItems`, with three columns **absent rather than
zeroed**: this client resolves a bag slot's enchants to `SpellItemEnchantment` *names* at the app
boundary and keeps no random-properties id for a container slot, so `permanentEnchantId`,
`tempEnchantId` and `randomPropertiesId` are not there. A zeroed enchant id would be a claim.

**`GetItemIdCooldown` returned the wrong *kind* of value.** It answered `start, duration, enable` —
the stock triple. At the version we report it is a table, and the addon layer is what settles it:
`API.GetItemCooldownInfo` and `API.GetSpellCooldownInfo` **return these calls' results directly**
(`NampowerAPI.lua:1950`, `:2035`) and their callers index them. `cd.gcdCategoryRemainingMs` is the
primary path of `API.GetGCDRemainingMs`, which the `[gcd]` and `[nogcd]` macro conditionals divide
by 1000 — against a triple that is `(0.0).gcdCategoryRemainingMs`, which raises. Nothing in the
corpus calls those two wrappers today, so the bug was latent rather than live; it was still wrong.

Two decisions written down at the code:

- **Every `*RemainingMs` is derived in the binding, from `GetTime()` and the leg's absolute
  start.** A remainder is the one column that changes every frame, and pushing it would churn the
  spellbook diff sixty times a second — the feed's own note says the absolute start is what keeps a
  running cooldown out of that diff.
- **The reach is the player's book, pet book and bags, which is narrower than upstream's.** It
  reads the client's whole `SpellHistory`; this reads the per-slot legs those feeds already carry.
  For a spell the player has not learnt the answer is the same either way, and the one live
  consumer asks about a book spell by construction (`API.GetGCDRemainingMs` probes with
  `GetSpellName(1, BOOKTYPE_SPELL)`).

**One count the earlier sweep got wrong, worth correcting here**: `GetSpellPower`'s "7 call sites"
are `BetterCharacterStats`' own method `BCS:GetSpellPower(school)`, not nampower's global. Nothing
in the corpus calls the global at all — the only mention is a comment in
`SuperCleveRoidMacros/ClassicAPI.lua:272` saying it reads the same client field. A bare name match
is not a call site.

### The `Spell.dbc` row — `GetSpellRec` and seven columns `GetSpellRecField` answered nil for

**Built**, and this one is a measured gap rather than a completeness exercise. Counting what the
corpus actually asks `GetSpellRecField` for: `name` (4 sites), `school` (3), `stackAmount` (2),
`spellIconID` (2), then one each of `rank`, `rangeIndex`, `mechanic`, `manaCost`,
`effectMechanic`, `effectApplyAuraName`. **Seven of those ten answered nil** — the binding knew
three names. DoiteAuras caps its stack display on `stackAmount` (`DoitePlayerAuras.lua:539`) and
`SuperCleveRoidMacros` classifies a crowd-control effect off the two arrays
(`Utility.lua:7776-7794`), so each nil was a feature quietly off.

The names are the DLL's own, read off its pool in `Spell.dbc` column order (`0x91d68`–`0x92460`):
eighty of them. The mapping to `benilla_formats::SpellDisplay` lives in
`benilla-app`'s `ui_script/spell_rec.rs` — beside the struct it reads, because a copy on the VM side
would be free to drift — and `GetSpellRec(spellId)` is that same field list walked through that
same per-field reader, so the two verbs cannot answer differently for one name. A test asserts
exactly that, key by key, over one row.

**The array columns are a 1-based table of three, which is measured and not guessed.**
`SuperCleveRoidMacros` walks `GetSpellRecField(spellID, "effectMechanic")` as
`for i = 1, 3 do local em = effectMechanics[i]`. `totem`, `reagent` and `reagentCount` take the
same shape, two and eight long.

One new DBC column: `StackAmount`, column **39**, bracketed by two constants this tree already had
(38 `ModalNextSpell`, 40 `Totem[0]`). It is the only one added — fifteen further names upstream
answers are left nil rather than putting fifteen unused `u32`s on a struct the spell catalog holds
one of per row. They are listed at `FIELDS` with that reason, so the gap is a decision and not an
omission: `attributesEx4`, `targetCreatureType`, `procFlags`, `procCharges`,
`manaPerSecondPerLevel`, `maxTargetLevel`, `maxAffectedTargets`, `dmgClass`, `spellPriority`,
`spellVisual2`, `minFactionId`, `minReputation`, `requiredAuraVision`,
`effectPointsPerComboPoint`, `dmgMultiplier`.

`GetSpellRecField`'s three string columns keep the spellbook fallback the verb had before the
probe: a VM with a book and no catalog — a capture, or the boot VM before `ui_action`'s loader
runs — still answers a learnt spell's name and rank, which is what `GetSpellNameAndRankForId`
beside it does from the same `spell_display`. Every other column is a DBC row and has nowhere else
to come from.

### The trinket cooldown — and a stock verb that had been answering "cold" since it was written

**Built: `GetTrinketCooldown`, `UseTrinket`, `GetSpellRangeData`, `SetLocalRaidTargetIndex`,
`GetQuestLogQuestIds`, `GetQuestDialogQuestId`, `CombatLogFlush`.**

The find on the way through is not a nampower verb. **`GetInventoryItemCooldown` is a stock 1.12
verb and it answered `(0, 0, 1)` unconditionally** — the shape was right and the number was always
"cold", so nothing errored and no worn trinket ever drew its cooldown swirl on the character pane.
Stock `PaperDollFrame.lua:691` calls it on every slot update. Feeding an equipped slot's cooldown
for `GetTrinketCooldown` fixes that one too, off the same column, and the test runs
`CooldownFrame_SetTimer`'s own arithmetic against it.

The feed is `ui_char::slot_view`, keyed on the (use spell, item entry) pair exactly as the bag
feed's is — `Cooldowns::info` matches an item record on both — so one trinket reads the same
cooldown from the doll and from a bag.

**The risk in that change was the gate, and the first test for it was vacuous.** `feed_char` is
behind a change gate, and no descriptor moves when a cooldown is armed, so `Cooldowns::feed_epoch`
had to become a gate input or the swirl would appear only on the next frame something unrelated
changed. The first test passed with that input deleted: `run_system_once` builds a fresh system
each call, so the gate's `Local` memo resets and `vm_reset` opens the gate every time. A test for a
gate input has to run the system through the schedule (`add_systems` + `update`), or it proves
nothing. Rewritten that way, it fails with the input removed — verified by probe.

Two also worth recording:

- **`GetSpellRangeData(rangeIndex)` answers three values, not a table.** Every table-returning verb
  in this DLL has its key names in the string pool; this row's are not there, so a flat row is what
  it answers. `flags` bit 0 is the melee family, where the engine takes the combat-reach sum
  instead of the authored pair — a caller that ignores the bit reads 0..5 for every melee ability,
  which is why the binding says so.
- **`CombatLogFlush()` is a no-op, deliberately defined.** Upstream buffers its combat-log writes
  and this empties the buffer, so what an addon asks for is "my lines are on disk now".
  `ui_chat/logging.rs` writes each line to an **unbuffered** `std::fs::File` as the window shows
  it, so that postcondition already holds at all times. Defining it is the honest answer: the
  capability is present, and a missing global makes `HasFeature` report it absent when it is not.

**The four measured-out names — built too, on grom's "62/62".** Each had a reason for being out;
each reason turned out to be answerable, and where it was not the deviation is stated.

| Name | What it took, and what it cost |
|---|---|
| `GetSpellPower(school)` | **delegated to `GetSpellBonusDamage`**, which this client already answered. They are one number under two mods' names — `SuperCleveRoidMacros` says so itself ("Reads the same client field nampower's `GetSpellPower` does") — and delegating is the only way to guarantee they cannot drift. The earlier "needs a descriptor band fed" was wrong: it was already fed |
| `GetRaidTargets()` | the 8-slot **board**, now pushed beside the party roster. The earlier reason — "a scan over named tokens would silently omit a marked unit" — was right about the scan and wrong about the alternative: `GroupState::raid_targets` is the reference's own table and copying it costs eight words a push. A mark with nothing on it is **absent**, because a zero GUID is a string that passes `if t[4]` |
| `LearnTalentRank(page, index, rank)` | one `LearnTalent` press per missing rank, which is what a player clicking the button does. The earlier reason — the burst cannot be checked before it is sent — is true and is not a reason to withhold it: the check that matters is the server's and the client has never had another. What *can* be checked locally is, so a rank already held queues nothing and one past the maximum is clamped rather than sending presses the server will refuse |
| `GetUnitData(unitToken, [copy])` | the whole descriptor, from a new raw block on `UnitState` (`ui_script/unit_rec.rs`). The earlier reason — "a decision about which fields" — is now a table of seventy columns under the DLL's own names, and `GetUnitField`'s scalar half reads the same block, so the two cannot answer differently for one name |

**The indices for `GetUnitData` are derived, and the derivation is checked.** Only thirteen
`FIELD_UNIT_*` constants existed in this tree; the rest come from 1.12's `UnitFields` block sizes.
Those thirteen are spread from index 22 to 147, and every one lands exactly where the layout puts
it — thirteen independent confirmations, run as a test rather than asserted in a comment, alongside
one that no two columns overlap and one that nothing falls inside the aura blocks' 47..=124.

Three decisions at that mapping:

- **An unstreamed column is absent, not zero.** `at()` is `get_raw`'s strictness rather than
  `get_u32`'s absent-is-zero convenience: `health = 0` for a unit whose health has not arrived is a
  number a caller divides by, and nil is what their own guard already tests.
- **`aura` and `auraApplications` come from the filtered per-unit aura list**, not the raw slots —
  the same place `GetUnitField` has always answered them from. The two verbs must not disagree
  about which auras a unit has, and the filter drops exactly the ones a tracker does not want.
- **`status` and `zoneId` are left out** of nampower's seven computed columns. Nothing in the
  string pool or the corpus says what `status` is a status *of*, and a zone is only knowable for
  the player. The other five (`guid`, `posX`, `posY`, `power`, `maxPower`) are filled by the
  caller, which knows them.

### The queue, and the one verb that needs it — 62/62

**Built**, on grom's "62/62": `QueueSpellByName`, `QueueScript`, `ChannelStopCastingNextTick` and
`DisenchantAll`.

> **Superseded by "The press-interception half, built" below.** The paragraph that stood here said
> the press half was deliberately unbuilt and its twenty CVars stored-only. It is built now, on
> grom's say-so and with a live test to follow; the slots are still the ones described in this
> section, because upstream has one queue.

**Upstream's queue has two halves, and both are built now.** The Lua surface — "remember this spell
and send it when the client will accept it" — is `spell/queue.rs`, below. The half that intercepts
**every ordinary press** is `spell/np_press.rs`, and the section after this one covers it. They
share the three slots and the one `SPELL_QUEUE_EVENT`: upstream has one queue, and a second set of
slots beside it would be a different feature wearing the same name.

**Three slots, because upstream has three and its own event says so.** `SPELL_QUEUE_EVENT`'s first
argument is `0`/`1` on-swing queued/popped, `2`/`3` normal, `4`/`5` non-GCD — so the queue is keyed
by what *kind* of cast a spell is, and the kind comes off its own `Spell.dbc` row through the same
three tests the send path makes. Each slot pops on its own condition: non-GCD and on-swing as soon
as no cast guards (neither uses the global cooldown), normal when the GCD has run out too.

Three decisions at the queue:

- **A replacement raises no popped event.** A second queue of one kind replaces the first — which
  is upstream's own behaviour, its log line being `Replacing queued nonGcd spell X with Y` — and the
  replaced entry was never sent. A consumer counting pops against queues would otherwise see one
  too many.
- **An expiry raises nothing either.** `*_POPPED` means "this spell was sent"; a timed-out entry
  was not, and upstream has no code for one.
- **The expiry is measured from the end of the cast in flight**, not from the moment of queueing,
  so a player who queues early during a three-second cast is not punished for it. A lapsed
  deadline cannot shorten the window below a fresh queue's.

**`DisenchantAll` is specified completely by the DLL's own strings**, which is why it is built the
way it is rather than designed here. `0x93087`–`0x932d0` carries the argument note
(`includeSoulbound: optional number - pass 1 to include soulbound items (defaults to 0)`), the
precondition (`You do not have the Disenchant spell`), the three quality keywords (`greens`,
`blues`, `purples`), every stop reason, and the three chat lines — one of them as a Lua chunk that
builds the item link with `GetContainerItemLink`.

**"move during cast to cancel" is the abort, and it needed nothing new.** Moving already cancels a
cast here (`inflight.rs`'s `local_self_cancel`), the cast then fails, and a failed cast stops the
run — so the one piece of machinery a sequencer usually needs is the client's own, and the player's
way out is the one upstream documents.

**How a step's outcome is read: the item is gone, or it is not.** There is no "disenchant
succeeded" packet; what happens is the item leaves the bag. Each step remembers the guid it cast at
and waits for it to vanish, with a ten-second deadline. Gone is success and the run continues;
still there past the deadline is a failure and the run stops with upstream's own line. An
observable test with no new wire plumbing — right for the same reason the cast bar's own edges are,
that the thing the player sees is the thing the client keys on.

### The whole registered list, accounted for

With the registration table read (the section above), the surface is no longer a count of what a
heuristic flagged. It is **62 names**, every one of which is now in exactly one of these buckets.
`comm -23` against `dump_globals` is the check, and it is reproducible:

```
strings -a -t x nampower.dll \
  | awk '{a=strtonum("0x" $1); if (a>=0x7c6cc && a<=0x7cb50) {$1=""; print substr($0,2)}}' \
  | grep -E '^[A-Za-z_][A-Za-z0-9_]*$' | sort -u > /tmp/np
cargo run -q -p benilla-ui --example dump_globals | cut -f1 | sort -u > /tmp/ours
comm -23 /tmp/np /tmp/ours
```

| Bucket | Count | Names |
|---|---|---|
| **Built** | **62** | `CancelPlayerAuraSlot`, `CancelPlayerAuraSpellId`, `CastSpellByNameNoQueue`, `CastSpellNoQueue`, `ChannelStopCastingNextTick`, `CombatLogFlush`, `CustomFileExists`, `DisenchantAll`, `EncryptPassword`, `EncryptedServerLogin`, `ExecuteCustomLuaFile`, `ExportFile`, `FindPlayerItemSlot`, `GetBagItem`, `GetBagItems`, `GetCastInfo`, `GetCurrentCastingInfo`, `GetEquippedItem`, `GetEquippedItems`, `GetItemIconTexture`, `GetItemIdCooldown`, `GetItemLevel`, `GetItemStats`, `GetItemStatsField`, `GetNampowerVersion`, `GetPlayerAuraDuration`, `GetQuestDialogQuestId`, `GetQuestLogQuestIds`, `GetRaidTargets`, `GetSpellDuration`, `GetSpellIconTexture`, `GetSpellIdCooldown`, `GetSpellIdForName`, `GetSpellModifiers`, `GetSpellNameAndRankForId`, `GetSpellPower`, `GetSpellRangeData`, `GetSpellRec`, `GetSpellRecField`, `GetSpellSlotTypeIdForName`, `GetTrinketCooldown`, `GetTrinkets`, `GetUnitData`, `GetUnitField`, `GetUnitGUID`, `ImportFile`, `IsAuraHidden`, `IsSpellInRange`, `IsSpellUsable`, `LearnTalentRank`, `PlayerIsMoving`, `PlayerIsRooted`, `PlayerIsSwimming`, `QueueScript`, `QueueSpellByName`, `ReadCustomFile`, `SetLocalRaidTargetIndex`, `SetMouseoverUnit`, `StartItemExport`, `UseItemIdOrName`, `UseTrinket`, `WriteCustomFile` |


**62 of 62.** The `comm -23` above is the check, and it prints nothing.

`CastSpellNoQueue` and `CastSpellByNameNoQueue` became meaningful with the press half: they take
the ladder entry that skips the queue (`CastLadder::send_now`), so a macro that has already decided
*when* to cast is not held by the client deciding to cast later instead. Before the press half they
were the plain cast, which was the honest mapping at the time and is no longer the whole story.

### The press-interception half, built

`spell/np_press.rs`. A press that the client would refuse for a **timing** reason is held in the
same slot an explicit `QueueSpellByName` would use, and the drain sends it the moment the guard
clears. No packet, no global cooldown, no error line while it waits.

**It shipped doing nothing, and the reason is worth writing down here rather than only in the
code.** `cvars.rs` announces a `CvarChanged` only when a value *moves*, and `config.toml` holds only
the rows that left their defaults — so a row the player never touched never reaches an `on_cvar`
observer, and the resource's own `Default` is the live configuration for the whole session. Both
`PressRules` and `SpellQueue` derived `Default`, which meant every toggle false, every window 0 and
every buffer 0 on the day this landed: the queue held nothing, and `SpellQueue`'s zero window
expired each explicit entry on the frame it was queued. Fourteen of the sixteen rows have a
non-zero registered default. Both now hand-write `Default` with the registered values, welded by
`np_press.rs::the_default_is_the_registry`, and a sweep of the other nine CVar-cached resources
found no further victims. What caught it was the player's own `WoWCombatLog.txt` — 147
`Sunder Armor: Not yet recovered` against 163 landed Sunders, in bursts a fifth of a second apart —
because every line this module writes is `debug!` and the default filter is INFO. So the drain now
prints one `info!` a minute when something moved, carrying held/sent/dropped/retried/fell-through
**and the live windows and buffers**: a line of zeroes diagnoses this class of fault by itself.

**Where the rung sits, and the one deviation that comes of it.** Five rungs stay above it — the
profession opener, the auto-repeat re-press, the dead caster, the targeting cursor's clear and the
on-swing re-press — because each is what the press *means* whatever is in flight, and holding them
would change the meaning. Everything below it is a real refusal the player should read: no reagent,
no weapon, out of range, no power, stunned, moving, wrong form. Upstream hooks the client's cast
entry and so holds presses that would fail for those reasons too, which means its error arrives
when the entry pops, a second later, about something the player has stopped doing. Refusing them
immediately is the deviation, and it is the better half of the trade.

**What a window measures.** Upstream publishes four and no sentence saying. Two readings fit the
names: how long an entry survives, or how close to the guard's end a press must land. This takes
the first, for three reasons — `spell/queue.rs` already reads `NP_SpellQueueWindowMs` that way, and
one number meaning two things in one client is a trap nobody finds twice; upstream's own `Replacing
queued nonGcd spell X with Y` means the last press wins, so holding every press costs nothing in
staleness; and the admission reading would make the 250 ms cooldown window refuse almost every
press made during a global cooldown, which is the exact complaint nampower exists to answer.

Two rows do read a window as a threshold on remaining time, and both say so themselves:
`NP_InterruptChannelsOutsideQueueWindow`, whose name states one, and `NP_CooldownQueueWindowMs`,
which has to be one. A cast or a global cooldown ends in a second or two; a spell's own cooldown can
be half an hour. Holding that press means either firing it half an hour later or swallowing it with
no error line, and a Hearthstone pressed on cooldown has to still say "Item is not ready yet" — so
a quarter of a second, which is what the row defaults to, is an allowance for pressing a touch early
rather than a queue.

**The guard reopens early, and that is the headline.** `PendingCast` now keeps two timestamps where
it kept one. The **guard** reopens at the cast's own already-known length plus
`NP_MinBufferTimeMs`; the **record** still lives for the cast plus two seconds, so a `SMSG_SPELL_GO`
or `SMSG_CAST_RESULT` arriving a round trip later is still recognised as the answer to that cast.
Splitting them is not tidiness: the `modalNextSpell` chain that starts a hunter's Auto Shot reads the
record, and a record that died with the guard would break shooting.

The buffer is **not** a latency figure, which is why upstream's default is 55 ms and not a ping. Our
packet reaches the server about half a trip after the send; the server starts its cast then and
finishes half a trip after our own cast time elapses. A next cast sent at exactly `cast_time`
therefore arrives just as the server frees up, and the latency cancels out of the arithmetic
entirely. The buffer is jitter margin on top. `NP_NonGcdBufferTimeMs` is wider (100 ms) because a
non-GCD spell has nothing *but* the guard between two presses.

**`NP_RetryServerRejectedSpells` is the mitigation for that early guard**, and that is why upstream
defaults it on. If the margin is ever wrong — jitter, or a server cast time that differs from ours —
the server refuses the next cast and without a retry the press is simply gone. It goes back in its
slot **once**, held a buffer's worth, on exactly two reason codes: `0x3c` not-ready and `0x61`
another-action, the two an early guard can cause. Every other refusal is the server telling the
player something true, and re-sending one would be a packet a second that never succeeds. Upstream's
own set is not published and its log line (`" spell queued + ignored code "`) hints at a wider one;
a narrower set is the safe direction to be wrong in.

| Row | State | Note |
|---|---|---|
| `NP_QueueCastTimeSpells` | **LIVE** | Holds a press of a spell with a cast bar. Also the addon's presence probe |
| `NP_QueueInstantSpells` | **LIVE** | The same for an instant |
| `NP_QueueChannelingSpells` | **LIVE** | Whether a press made while a channel runs is held |
| `NP_QueueTargetingSpells` | **LIVE** | The terrain-cursor class, named by `cast_target::wants_terrain_click` — implicit target 16, or a location word with no unit bit. Deliberately *not* the item/locked/GameObject cursors, which want a click on a thing rather than a patch of ground |
| `NP_QueueOnSwingSpells` | **LIVE** | Default 0, as upstream's is "changed with 1.17.2 due to changes to on swing spells" |
| `NP_SpellQueueWindowMs` / `ChannelQueueWindowMs` / `CooldownQueueWindowMs` / `TargetingQueueWindowMs` | **LIVE** | See "What a window measures" above. The general one covers both a cast in flight and a global cooldown, which is what its unqualified name can mean |
| `NP_MinBufferTimeMs`, `NP_NonGcdBufferTimeMs` | **LIVE** | The guard's reopening margin |
| `NP_InterruptChannelsOutsideQueueWindow` | **LIVE** | A press while a channel has more than `NP_ChannelQueueWindowMs` left ends the channel instead of being held. Off by default |
| `NP_ReplaceMatchingNonGcdCategory` | **LIVE** | On, a non-GCD press takes a held slot only when the two share a `Spell.dbc` category — and a category of 0 means "no shared cooldown", so two of those do not match. Off by default, which is the plain always-replace |
| `NP_RetryServerRejectedSpells` | **LIVE** | Above |
| `NP_MaxBufferIncreaseMs`, `NP_OptimizeBufferUsingPacketTimings` | stored | Upstream's *dynamic* tuning of the buffer from observed packet timings. **Off in its own defaults**, so nothing changes by not having it; building it means a model of this realm's jitter, which is measurement rather than a binding |
| `NP_OnSwingBufferCooldownMs` | stored | A rate limit on re-queueing an on-swing strike. The slot is live; what is missing is anything to rate-limit, since a re-press of the queued strike already takes the reference's own silent bail (`6e4d43`) and so cannot queue twice |
| `NP_ChannelLatencyReductionPercentage` | **LIVE** | How much of the measured round trip comes off a channel's named end before the queue stops treating it as a guard, so a press held through a channel is not sent a round trip late. The arithmetic is the cast buffer's again, and worth writing down because "send early" sounds reckless: the server starts the channel at `T` and ends it at `T + duration`, we learn of it half a trip later, so our own end is already half a trip *after* the server is free — trimming 75 % of `L` puts a packet at the server a quarter of a trip after its own end. The named end, not the slack-inflated one, for the same reason. With no pong measured yet nothing is trimmed |

**A held entry's window is measured from the guard's *live* end, not the one stamped when the
press was made.** A fixed deadline reads right and has a hole in it: a cast pushed back twice
(`SMSG_SPELL_DELAYED`) ends after the window a press made at its start was given, so the entry
would time out while the thing it is waiting for is still running — and the press would vanish with
no packet and no error line, which is the one failure mode a player cannot describe. The same hole
swallows a press held through a cast whose global cooldown then outlasts the window. So the base
ratchets forward while anything still guards, and only ever forward.

**One behaviour worth knowing before testing.** Pressing a spell during a long cast holds it for the
whole cast and fires it at the end — the last press wins, so pressing three different spells during
a Pyroblast fires the third. That is upstream's `Replacing queued nonGcd spell X with Y` applied to
presses, and it is what "queue the next spell" means in practice. What it is *not* is a queue of
several casts in a row.

### The event table, accounted for

The same read gives **59 event names** (`0x7c198`–`0x7c658`). Their argument lists are upstream's
`EVENTS.md`, and for the cast family pfUI's `libs/libdebuff.lua:909-945` corroborates every column
from the consumer side — it destructures `arg2`=spellId, `arg3`=casterGuid, `arg4`=targetGuid,
`arg6`=castTime, `arg7`=channel duration, which is exactly the documented order.

| Bucket | Names |
|---|---|
| **Fired** | the aura eight — `BUFF_ADDED_SELF`, `BUFF_REMOVED_SELF`, `DEBUFF_ADDED_SELF`, `DEBUFF_REMOVED_SELF`, `DEBUFF_ADDED_OTHER`, `DEBUFF_REMOVED_OTHER`, `AURA_CAST_ON_SELF`, `AURA_CAST_ON_OTHER` (`ui_aura.rs`, `ui_cast_events.rs`) — the cast ten: `SPELL_START_SELF`/`_OTHER`, `SPELL_GO_SELF`/`_OTHER`, `SPELL_FAILED_SELF`/`_OTHER`, `SPELL_DELAYED_SELF`, `SPELL_CHANNEL_START`, `SPELL_CHANNEL_UPDATE` (`ui_cast_events.rs`), `SPELL_CAST_EVENT` (`ui_self_cast.rs`), and `SPELL_QUEUE_EVENT` (`ui_spellbook.rs`, off `spell/queue.rs`'s own rows — every mutation of the queue goes through `queue`/`pop`, so a code cannot be dropped by a caller that forgets to emit one) |
| **Deliberately absent** | `BUFF_ADDED_OTHER`/`BUFF_REMOVED_OTHER` — diffing the helpful half of every streamed unit, which nothing registers (the `AuraEdge` doc says so at the enum); `SPELL_DELAYED_OTHER` — upstream's own note is that the server only sends the packet to the affected player, so it never fires there either |

| **To fire, needs its own producer** | `KEY_DOWN`/`KEY_UP`, and nothing else — see "nampower's combat-log family" below for the other thirty-five, which are now fired. **The enum is no longer the blocker.** It was read out of `WoW.exe` on 2026-10-31, from the name parser `SetBinding` resolves a key string through (`0x4886f0`), and transcribed into `bindings::chord::key_code` with a test per bank: ASCII is the byte itself (`KEY_A = 65`); the numpad bank is the digit plus `0xd0` (`NUMPAD0 = 0x100`) with `+ - * / .` at `0x10a`..`0x10e`; the specials run contiguously from `ESCAPE = 0x200` to `PAGEDOWN = 0x20d`, then `NUMLOCK = 0x20f` and `PRINTSCREEN = 0x212` with holes between; the function keys are `0x2ff + n` (`KEY_F1 = 768`), and `NUMPADEQUALS` sits past them at `0x30c`. `CAPSLOCK`, `SPACE` and the mouse-wheel names take no code from that parser and answer `None` rather than a guess. What is left is the **producer**: the pair is nampower's keyboard hook, the same hook the press-interception queue uses, so firing them belongs with that decision rather than ahead of it |


### nampower's combat-log family — 35 events off a decode that was already there

The whole of the "needs its own producer" bucket above, bar two keys. `ui_np_events.rs`.

**Why it was cheap, and why the earlier reasons were wrong.** The rows above said
`AUTO_ATTACK_*` needed "a melee-swing edge no path here raises" and `SPELL_HEAL_*` needed "the
heal amount off `SMSG_SPELLHEALLOG`, which nothing reads yet". Both were about the **cast** path,
and both were false about the tree: `combat_log/` has parsed `SMSG_ATTACKERSTATEUPDATE`,
`SMSG_SPELLHEALLOG`, `SMSG_SPELLENERGIZELOG`, `SMSG_SPELLLOGMISS`, `SMSG_SPELLDISPELLOG`,
`SMSG_SPELLDAMAGESHIELD`, `SMSG_ENVIRONMENTALDAMAGELOG` and `SMSG_PERIODICAURALOG` since it was
written — that is where the chat lines come from. This module is a second consumer of the same
`SessionEvent`, which is also what stops its arguments drifting from the chat log's.

That is the general lesson of the last three rounds, now three for three: of the reasons written
down for why a nampower feature was not built, the ones that turned out to be wrong were wrong in
the same way — they described what one subsystem could not do, when the answer was in a different
subsystem that already did it.

| Event | Source | Note |
|---|---|---|
| `SPELL_DAMAGE_EVENT_SELF`/`_OTHER` | `SpellDamageLog`, and a `PERIODIC_DAMAGE` tick | `arg5` is upstream's comma-joined `absorb,block,resist`; `arg8` its `effect1,effect2,effect3,auraType` off `Spell.dbc` |
| `AUTO_ATTACK_SELF`/`_OTHER` | `AttackerState` | `sub_damage_count` was added to the struct for `arg6`: vmangos writes one block, a server splitting a swing across schools writes more |
| `SPELL_HEAL_BY_SELF`/`_BY_OTHER`/`_ON_SELF` | `SpellHealLog`, `PERIODIC_HEAL` | A self-heal fires **two**, which is the only reading under which all three names mean something |
| `SPELL_ENERGIZE_BY_SELF`/`_BY_OTHER`/`_ON_SELF` | `SpellEnergizeLog`, `PERIODIC_ENERGIZE` | Same two-of-three shape |
| `SPELL_MISS_SELF`/`_OTHER` | `SpellLogMiss` | One event per row of the packet's own miss list |
| `DAMAGE_SHIELD_SELF`/`_OTHER` | `DamageShield` | `arg1` is the shield's **bearer**, which is the packet's first guid — nampower passes a packet's fields in wire order, which is what makes these argument lists checkable rather than guessed |
| `ENVIRONMENTAL_DMG_SELF`/`_OTHER` | `EnvironmentalDamageLog` | |
| `SPELL_DISPEL_BY_SELF`/`_OTHER` | `SpellDispelLog` | One per aura removed |
| `UNIT_DIED` | a `UNIT_FIELD_HEALTH` edge to zero | **The edge, not the dead flag**: the flag is also set by a create of an already-dead corpse, and `FieldChanged` deliberately raises nothing for a create — so the edge is what keeps "died" meaning died rather than "was first seen dead" |
| `BUFF_UPDATE_DURATION_SELF` / `DEBUFF_UPDATE_DURATION_SELF` | `SMSG_UPDATE_AURA_DURATION` | The packet carries a slot and a time; the spell id comes from the player's own aura block and the half from the slot, at the same 32 the block splits at. `arg3` is `GetTime()`×1000, **not** the reference's `GetTickCount` — that counter is unreachable from Lua, so an addon can only compare against `GetTime`, and the difference the argument is used for (`expiration − duration` = now) is the same either way |
| the thirteen `UNIT_*_GUID` / `PLAYER_GUILD_UPDATE_GUID` | `net::FieldChanged` | One shared producer over the descriptor-edge stream, one field to one name. `UNIT_NAME_UPDATE_GUID` is the exception: a name is not a descriptor field here, it arrives from `SMSG_NAME_QUERY_RESPONSE`, so it has its own handler on that packet |
| `UNIT_COMBAT_GUID` | `UnitCombatFeedback` | The same stream 1.12's own `UNIT_COMBAT` drains, so the action word is the reference's own classification rather than a second reading of the hit bits. Stock fires only for the tokens naming a unit, which is why the GUID form exists |

**A registration is the switch.** Upstream's README calls every `NP_Enable*Events` CVar
*deprecated* — "registering the event is preferred" — so `refresh_listeners` reads the VM's own
registration table (the same one `GetFramesRegisteredForEvent` reads) and a family is wanted when
its CVar is set **or** something is listening. Without that, three of the eleven families have no
CVar at all and would be unreachable for every addon, and `SPELL_ENERGIZE_*` unreachable for all
of them, since nothing installed writes its switch. It is also what keeps the cost honest: with
nobody registered, a damage packet queues nothing rather than building eight arguments and two
formatted strings for a fire that reaches no frame.

**The descriptor indices are written out and then cross-checked**, against `unit_rec::FIELDS`
(derived from 1.12's own block sizes) and the `FIELD_UNIT_*` constants `benilla-protocol` exports.
A hand-written descriptor index is exactly the number that is plausibly wrong and silently so: the
event simply never fires, which no amount of play distinguishes from "the server never sent one".

**Nothing installed registers one of the thirty-five.** They are built because the surface is the
deliverable, not because an addon here is waiting — so this round changes nothing visible in play,
and that is the honest expectation to set before testing it.

### The CVar table, 49/49

`strings nampower.dll | grep -oE '\bNP_[A-Za-z]+\b'` is the DLL's whole CVar table, and
`comm -23` against `cvars.rs`'s own rows now prints nothing. Fifteen names were missing, and the
reason is the same mistake the function list started from: the first pass took the list off
`NampowerSettings`' own writes rather than off the binary.

| Row | State | Note |
|---|---|---|
| `NP_ChatBubbleDistance` | **LIVE** | Writes the same `BubbleConfig::range_sq` SuperWoW's `ChatBubbleRange` writes — not a conflict to resolve, since both DLLs hook one cull and the last write wins there too. Ships **20** yd, the reference's own cull, not upstream's 60: a default is what a player who never touched the setting gets, and tripling the distance bubbles appear at is a visible change nobody asked for |
| `NP_ChatBubblesWhisper` / `Raid` / `Battleground` | **LIVE** | Three kinds the reference bubbles never. `Raid` is the raid-**leader** and **warning** kinds, which is upstream's own wording — reading it as "raid chat" would bubble every `/raid` line |
| `NP_EnableLocalSetRaidTarget` | **LIVE** | Solo, the wire leg marks nothing at all: the server answers by echoing to a group that is not there. This switch routes it to the local board instead — the path SuperWoW's `"local"` argument already built |
| `NP_EnableSpellEnergizeEvents` | **LIVE** | The seventh `NP_Enable*`; nothing installed writes it, which is why it was missed |
| `NP_SpamProtectionEnabled` | **LIVE** | A repeat press of the cast already in flight is swallowed rather than held — which is also the reference's own silent bail (`6e4d43`), so the two agree. Off, such a press may replace itself in its slot |
| `NP_QuickcastOnDoubleCast`, `NP_QuickcastTargetingSpells`, `NP_DoubleCastToEndChannelEarly` | stored | The double-press family, **all three off in upstream's own defaults**. Each needs the world point under the mouse *at press time*, which this client resolves in the click path (`spell/targeting/world.rs`) and not in the cast path, so wiring them means handing the ladder a camera ray — a real change whose feel wants its own test |
| `NP_PreventRightClickPvPAttack` | stored | Needs a hook in the right-click interact path, which decides target, interact and attack in one pass; its sibling `NP_PreventRightClickTargetChange` is stored for the same reason |
| `NP_PreventMountingWhenBuffCapped` | **live** | A mount press with all 32 positive aura slots taken is refused above the commit, so neither the packet nor the global cooldown is spent — `spell/np_press.rs`'s `mount_refusal`. The aura number (`SPELL_AURA_MOUNTED` = 78) is asserted against this realm's own `Spell.dbc` for three mount spells rather than taken from mangos' header, because a wrong one would make the refusal silently never fire. **One deliberate deviation, and upstream names the bug itself**: its settings label reads "Preventing mounting due to buff cap (breaks dismount)" — in 1.12 you dismount by re-casting the mount — so a press while `UNIT_FIELD_MOUNTDISPLAYID` is live is exempt here. Refused **silently**, as upstream's own report is a line in its debug log and 1.12's `SpellCastResult` has no code for "too many auras" |
| `NP_EnableEnhancedTooltips` | stored | Authored content rather than a binding: the numbers are in `Spell.dbc` columns this client reads, but what the lines say and where they sit is upstream's design, and guessing it produces a tooltip that is neither ours nor theirs |
| `NP_PreserveGreaterDemonAutocast` + the three `*AutocastData` | stored | Needs pet-autocast state keyed by demon rather than by the live pet guid. The three data rows are not settings at all — upstream's README calls them "managed automatically" — so they are registered to round-trip a write and nothing here will read one |

**Two upstream documents disagree** about the six `NP_EnableUnitEvents*` defaults: `EVENTS.md`
says 0, the README says 1. Those rows keep 0, and the disagreement costs nothing here, because a
default is not a behaviour under the registration rule above — every addon that wants the stream
either writes the CVar or registers the event.


**ClassicAPI's 70** are the remaining bulk and are tracked in `docs/classic-api-functions.md`
rather than here. The same caution applies twice over: its 999 pointed-at names include a great deal
that is not Lua surface at all, and the corpus intersection is the only part worth reading.


## Two addons asked for by name: AlternativeClassicActionBars and UnitPlates

Not grom's own install — `other-addons/` in the working tree, both for another player on this
fork. Measured with the survey and the read-back probe
(`cargo run -q --release -p benilla-app --example addon_harness -- <root> --verbose`, then
`--probe <Name>`), on a root holding only these two so neither borrows the other's globals:

| Addon | Loads | Session | Drew | What it does with our client |
| --- | --- | --- | --- | --- |
| [AlternativeClassicActionBars](https://github.com/TrusT-Codes/AlternativeClassicActionBars) 1.4.0-rc1 | clean | clean | 175 frames | 9 bars built, buttons shown, 69 of its own bindings registered and settable |
| [UnitPlates](https://github.com/Redbu11dev/UnitPlates) | clean | clean | overlay | adopts **every** seated nameplate and reads its name, health and level off ours |

**Packaging, not a client gap:** a GitHub zip unpacks as `UnitPlates-main`, and the reference
resolves an addon's manifest as `<Folder>/<Folder>.toc` (`manifest_in`, case-insensitively, as on a
Windows filesystem). A folder whose name does not match its `.toc` is invisible to the real client
too, so the folder has to be renamed `UnitPlates`. Nothing to fix here; worth saying once because
the failure is silent on both clients.

### What they needed that we did not have

- **A binding table spelled `bindings.xml`.** `ui_script::addons` asks for `Bindings.xml` by the
  reference's own fixed name (`0x51f400` reads the name, not a `.toc` entry) and the open was
  case-sensitive, so on Linux ACAB's 69 `<Binding>` rows never registered — silently, since an
  absent binding table is the normal case. Its whole keybinding surface was dead: hover-bind,
  edit-mode escape, every bar page key. Fixed by giving the Lua/XML side of the file namespace the
  same case-insensitive component walk the texture and font side has always had
  (`benilla_ui::loader::read_under`, shared by both crates' readers;
  `benilla_assets::loose_addon_file` is the asset-side original). Measured: 69 bindings listed by
  `GetBinding`, `SetBinding("CTRL-9", "ACABBIND1")` round-trips, and the addon's drawn-frame count
  went 42 → 175, because the login sequence had been stopping short of its bars.
- **`PixelUtil`** (`script/compat/classic_api/pixel_util.rs`). Called **unguarded** on ACAB's
  bar-geometry path, four sites, three of them the same question — one screen pixel in UI units.
  Not in ClassicAPI's published list, but ACAB disables itself without ClassicAPI, so on this
  server's kit it is present by implication. `GetNearestPixelSize`, `SetPoint`, `SetSize`,
  `SetWidth`, `SetHeight`, `GetPixelToUIUnitFactor`; the scale read falls back to the parent and
  then `UIParent`, because upstream's `region:GetEffectiveScale()` does not exist on a 1.12 texture.
- **`UnitXP("nop", "nop")` answering `true`.** The presence probe. `SuperCleveRoidMacros` keeps
  only `pcall`'s `ok`, but ACAB's `HasUnitXPSP3` wants `ok and result == true` — and the
  fall-through handed it the stock XP getter's `0`, which is truthy, so it passed the loose reading
  and failed the strict one. ACAB reported UnitXP_SP3 absent on a client that answers the whole
  family.

### Left alone, with the reason

- **`IsStackableAction(slot)`** — post-1.12 (not in `reference/1.12-globals.tsv`), not in
  ClassicAPI's list, and the stock 1.12 `ActionButton.lua` shows a slot's count off
  `IsConsumableAction` alone (`ActionButton.lua:274`, read off the chain). ACAB guards it
  (`Button.lua:1560`), so its absence costs exactly what a 1.12 client does: no count on a
  stackable non-consumable. Adding it would need a new feed column for a difference no reference
  client shows.
- **`CursorHasMacro()`** — also post-1.12, and **redundant here**: ACAB's `ButtonHasCursor`
  (`Button.lua:2112`) tests `GetCursorInfo() == "macro"` first, which this client answers, and only
  then falls through to the three `CursorHas*` getters.
- **`CleveRoids` / `QuestieOcto` / `ShaguTweaks.libhealth` / `pfDatabase` / `WoWTranslate_API`** —
  other addons' tables, every one behind a presence test. UnitPlates' `UPCompat.lua` is a file of
  optional integrations; those names are missing because those addons are not installed, which is
  the point of the file.
- **69 `Unknown frame type: Binding` log lines** when a `.toc` also lists its binding table, as
  ACAB's does. The reference logs one per row the same way (`0x6ee356`), and
  `loader/tests.rs`'s `a_bindings_document_loaded_as_framexml_raises_nothing` pins the count
  deliberately. Noise, faithfully.

### Round two: what the second player actually saw

He reported both addons "still not working" and sent four screenshots of the error panel. Not one
of the four was a fault in either addon — all four were **benilla telling him about things that
were either faithful or not his**, and the panel is the first place someone looks to find what is
broken in their interface:

| entry | count | verdict |
|---|---|---|
| `FloatingChatFrame.xml: SetScript("OnInputLanguageChanged") unsupported` | 1 | **ours** — a stock script slot we refused. Now in `SCRIPT_KINDS`, accepted and never fired, as the reference has it. The line is in the realm's *own* FrameXML, so every player met it on every login. |
| `bindings.xml: root element is <Bindings>, not <Ui>; tolerated` | 1 | noise — every `Bindings.xml` in the corpus has that root and ours reads it correctly. No longer said. |
| `bindings.xml: Unknown frame type: Binding` | 69 | faithful (the reference logs it too, `0x871124`), and the bindings all register — `GetBinding` answers for all 69. Now a **trace**: the terminal keeps it, the player's panel does not. |
| `SetOwner: unknown anchor 'BOTTOMRIGHT' on owner 'WorldFrame'` | 292 | `Turtle_ShopUI.lua:530`, the realm's own file, off his patch chain, and the reference accepts an unknown anchorType silently (mode 0). Now host-log-once and not retained. |

There is also a **packaging** answer, and it is the first thing to check with him: GitHub's "Download
ZIP" unpacks `Redbu11dev/UnitPlates` as a folder named **`UnitPlates-main`**, and it ships
`UnitPlates.toc` inside. The client looks for `<Folder>/<Folder>.toc` and finds nothing, so the
addon never loads at all — on this client or on the real one. Our own copy under `other-addons/`
has the same name, and the harness says so plainly: *"no manifest under
other-addons/UnitPlates-main — is that an addon folder?"*. It has to be renamed `UnitPlates`.

And the one he was really reporting, which was in neither addon: **nameplates would not turn on at
all.** `VPlateMode::default().range_sq` was `0.0`, and the gate is `distance_squared > range_sq` —
so zero does not mean "no cull", it means "cull everything at any distance". `NameplateRange` is a
registered CVar with default `"80"`, and a registered default is *not written to `config.toml`*, so
no `CvarChanged` ever fired and the field never left its derived value. Any player who had never
moved that slider got no nameplates, with both checkboxes ticked and V pressed.

And it is the other half of "UnitPlates does nothing" too: the gate `continue`s **before the plate
is seated**, so with `range_sq` at 0 no plate frame ever exists, and UnitPlates works by adopting
the plate frames under `WorldFrame`. One line, both symptoms.

This is the same trap documented three fields up for `occlusion` and `spread`, which were fixed by
writing their registered defaults into `Default`; `range_sq` was left behind. The overhead *names*
kept working the whole time, because `NameConfig::default()` already carried `80.0 * 80.0` — and
that asymmetry is exactly what made it look like an addon problem. `the_plate_range_default_agrees_
with_its_registered_cvar` now pins both to the registered row and to each other.

### The harness grew a `--plates` step

A nameplate addon is the one kind the survey could not see working: its subject is a `WorldFrame`
child that `vplates.rs` mints per frame, so with no plates seated the addon's scan finds nothing,
does nothing, and reports a clean load over an empty screen. `Step::Plates(n)` seats `n` live
plates through `sync_nameplates` and counts how many an addon has hung a frame on — which doubles
as the contract check on the plate's own shape, since a plate that stopped being a `Button`, or
stopped putting its border texture first, would read as an addon adopting nothing.

## The slam macro: a talent the engine never applied

`SuperCleveRoidMacros`' `[noslamclip]` picked Heroic Strike every time — 477 casts in grom's own
`WoWCombatLog.txt`, Slam not once — on a macro he reports working on the stock client. Three
answers were wrong before the right one, and all three are worth the space, because each of the
first two came with a green test.

### How the conditional is actually built

`Conditionals.lua` sizes the window itself:

```lua
local maxSlamStart = attackSpeed - CleveRoids.GetSlamCastTime()
if maxSlamStart <= 0 then return 0 end
return (maxSlamStart / attackSpeed) * 100          -- GetSlamWindowPercent
...
return CleveRoids.GetSwingPercentElapsed() <= maxPercent   -- ValidateNoSlamClip
```

`GetSlamCastTime()` is not a verb call. It walks the spellbook with
`GetSpellName(i, BOOKTYPE_SPELL)` for Slam, builds a **nil-parent `GameTooltipTemplate`** scanning
tooltip, calls `tooltip:SetSpell(slot, bookType)`, and reads `<name>TextLeft<i>` with `getglobal`
looking for `"%d+%.?%d* sec cast"` — with `DEFAULT_SLAM_CAST = 2.5` as its fallback. So the whole
conditional rests on one line of our spellbook tooltip, and on this realm a failed scan and a
correct scan return the same 2.5, which is why the number alone never discriminated.

### The three answers

| | Reading | Why it was wrong |
|---|---|---|
| 1 | Harness test, fixture `"1.5 sec cast"`, 44% window → "the chain is healthy" | 1.5 s is vanilla's Slam. Nothing on this realm ships it; the number was invented. |
| 2 | Fixture corrected off the realm's DBC to 2.5 s, 7.4% window → "the macro's own arithmetic, not ours" | The fixture was right. The conclusion was not: 2.5 is the *untalented* cast. |
| 3 | Our tooltip never applied spell-mod op `0xa` | His client reports **2.0 s**, not 2.5. |

What settled it was one live probe printing every term at once —
`mx=2.7 st=1.0255 u=2.7 c=2.5 w=7.4074` — which showed the swing speed and the swing timer both
healthy and left exactly one term standing.

### The defect

`Spell_C::GetCastTime` (`0x6e3340`) applies `SPELLMOD_CASTING_TIME` **inside itself**:

```
6e33aa:  mov    %eax,-0x4(%ebp)      ; base + perLevel·(level − baseLevel)
6e33b0:  cmp    %esi,%eax            ; row minimum
6e33b4:  mov    %esi,-0x4(%ebp)      ; …clamped to it
6e33b7:  push   $0xa                 ; op 10 = SPELLMOD_CASTING_TIME
6e33be:  call   0x6e6af0             ; value = (value + flat) · pct / 100
```

and the tooltip's cast line is a call to it, not a DBC read (`52eb48: mov 0x8(%ebx),%ecx` /
`52eb4b: push $0x1` / `52eb4d: call 0x6e3340`). We read `SpellCastTimes.dbc` directly, so a
talent-shortened cast showed its base length — a deviation `ui_action/mod.rs` and `cast_times.rs`
both *documented* without anyone pricing it.

The realm's numbers make the price concrete. Slam (1464/8820/11604/11605) is `CastingTimeIndex`
20, and row 20 is `{base 2500, perLevel 0, minimum 2500}`. Improved Slam is two ranks — 12862 and
12330, aura 107 / misc 10 / `basePoints` −251 and −501 with `dieSides` 1, a flat −250 or −500 ms
on op 10 against `SpellFamilyFlags` bit 21, family 4 (the five-rank version is `zzOLD`). So a 2/2
warrior casts Slam in 2.0 s.

On his 2.70 s main hand:

| Slam cast | no-clip window | share of the swing |
|---|---|---|
| 2.5 s (ours) | 0.20 s | 7.4% |
| 2.0 s (his client) | 0.70 s | 25.9% |

It is a size, not a sign. 0.20 s is narrower than human reaction time, so a player pressing by
hand overshoots it every press; 0.70 s he lands in every swing. 477-to-0 and "works just fine on
the normal client" are the same observation.

Note the **order**: the minimum clamp is 2500 and it runs *before* the modifier. Applying op
`0xa` before the clamp would pin Slam at 2.5 s for ever and look exactly like the bug it was
meant to fix.

### What changed

`Spells::cast_time_ms` is now `GetCastTime` — row resolve, minimum clamp, then op `0xa` — with
`cast_time_signed_ms` for the reference's `allowNegative` form that the tooltip's "Instant cast"
ladder needs (`0x52ebce`), and `cast_time_row_ms` kept for the one question that wants the row
alone: whether a spell has a cast time *authored* at all, which is `opens_cast_bar`'s gate.
The four live readers — the two `PendingCast` arms, the nampower press window and the
moving-refusal — and the tooltip's cast line all pass the modifier tables through. The tooltip
feed re-pushes on a level change too, since the cast line is level-scaled now.

Still deviating, and now written where it lives: the final `UNIT_MOD_CAST_SPEED` multiplier
(`6e342c`, taken only when `Attributes & 0x30` is clear) is not applied, because no site streams
unit field 139. It is 1.0 without a casting-speed aura, so it moves nothing a physical ability
does — a Curse of Tongues target's cast lines are the case that still reads short.

## SoftSpoken: one inert CVar toggle, two symptoms

grom reported SoftSpoken "play a voice line over and over", and that its **Silence NPC Voices**
option did nothing although it was on. Both are one deviation, and it is ours.

### The only cut primitive 1.12 gives an addon

SoftSpoken's own 1.12 shim says what it cannot do:

```lua
function SoundUtils:MuteChannel(channel, muted, fadeOut)
    -- Intentionally unsupported on this client.
end
function SoundUtils:StopSound(clip, fadeMs)
    SetCVar("MasterSoundEffects", 0)
    SetCVar("MasterSoundEffects", 1)
    clip.handle = nil
end
```

There is no Dialog channel to mute on 1.12, so the whole repertoire is that CVar pair. It is not a
hack the addon invented: toggling `MasterSoundEffects` off and straight back on is how a vanilla
addon stops a sound that is already playing, and the reference makes it work on the **enabling**
edge:

```
0x457500   the CVar callback: cl = !!value, tail-calls…
0x7a6570   …the flag store, edge-triggered (7a657f: je on an unchanged flag)
0x7a67a0   walks the live instance list; per node:
             flags & 0x2        → skipped (the cinematic bypass)
             flags & 0x4000008  → muted, not stopped (0x7a65a0)
             otherwise, and ONLY when enabling (7a67eb: test cl,cl / je):
               flags & 0x4      → 0x7a5950      stop
               else             → 0x7a4200      stop, then unlink (0x7604f0)
```

`0x7a5950` is unmistakable: it takes the node's stream handle (`+0x34`) and channel id (`+0x30`)
and calls the FMOD stop thunks. The *disabling* edge stops nothing at all — sounds run on, gated
silent at the pump, which is exactly what `SoundConfig::category_amp` already did by zeroing every
category. So our deviation was only ever half of the CVar, and the half we had was the half that
does not matter.

An earlier revision of `SoundConfig::enabled`'s comment said benilla's gain-zeroing "sounds the
same". It does, for a player moving the slider. It does not for an addon, and that difference is
the only sound-cutting primitive the era offers.

### The two symptoms

`SoundQueue:MuteGameDialogue` is gated on the player's option and is, on this client, nothing but
the toggle:

```lua
if not Addon.db.profile.Audio.AutoToggleDialog then return end
if Version.IsLegacyVanilla then
    if speakingOn then
        SetCVar("MasterSoundEffects", 0)
        SetCVar("MasterSoundEffects", 1)
    end
    return
end
```

`AutoToggleDialog` defaults to `(Version.IsLegacyVanilla or …)` — **true** here — which is why his
saved profile has no `Audio` block at all and the option was nonetheless on. The gate passed, the
toggle ran, nothing was cut: the NPC greeting played straight over the line being read.

The repeat is the same toggle spent on SoftSpoken's own clip. `SoundQueue:PlaySound` cuts *before*
it plays (`-- On Vanilla, interrupt NPC audio BEFORE playback`), and `StopKeeping` is documented as
"silence the head but keep its place: it replays from the start when Advance next reaches it, since
the client has no seek". With the cut inert the head never stopped, so the replay layered a second
copy on a first that was still going — a line over and over, over itself.

### What changed

`kit::cut_effects_on_reenable` stops every `SoundCategory::Sfx` channel when the edge is spent.
Music and ambience are left alone, matching the reference's mute-not-stop class; cinematic audio
never enters `SoundOutput::channels` at all, matching the `flags & 0x2` bypass.

Two details are load-bearing and both are pinned by tests:

- **The edge is armed by the CVar write, never sampled from the value.** The addon writes `0` and
  `1` inside one Lua call, so a system reading `SoundConfig::enabled` once a frame sees `true` on
  both sides and no edge at all. `EffectCutArmed` is set in the CVar observer, which is the one
  place that sees every write — and it is its own resource rather than a `SoundConfig` field
  because spending it needs `ResMut`, which as a field cost 43 ambiguous pairs against every
  `Res<SoundConfig>` reader.
- **The cut is spent between the Lua pass and the sound drain.** The reference stops synchronously
  inside `SetCVar`, which is *before* the `PlaySoundFile` that follows it in the same addon
  function. A cut applied after the drain would stop the new clip instead of the old one — the
  symptom inverted rather than fixed.

## Six things an Era-era addon assumes a 1.12 template or verb carries, and this realm's does not

grom's 2026-11-02 session: the settings window would not open, the pfUI panel at the bottom-right
corner stayed up through CineMode, and Cinematic's minimap button never joined pfUI's drawer. Five
of the six below are in the two ported addons, one is ours. The log that named them is
`benilla-config/Logs/benilla.log` at 10.882 s (40 of its 48 errors) and 46.1–46.2 s (the rest).

### `OptionsListButtonTemplate` has no `toggle`, and the newest AceGUI installed is the one that wins

`AceGUIContainer-TreeGroup.lua`'s `CreateButton` builds each category row from
`OptionsListButtonTemplate` and then writes `button.toggle.button = button`. On Era that `toggle` is
a child of the template, declared `parentKey="toggle"`. **This realm's template carries `$parentText`
and `$parentBar` and nothing else** (`Interface\FrameXML\OptionsFrameTemplates.xml`, whose OnLoad
sets `this.bar` and `this.text` by name), so the field is nil and the next line raises.

Three copies of AceGUI-3.0 are installed — SoftSpoken_Stories' at widget version 41,
MasterTradeSkills' at 42, and **OpenMapClassic's at 49**, which is a straight retail copy this port
brought in. LibStub keeps the highest version, so the retail one is the TreeGroup *every* addon's
config window gets, and the two 1.12 backports sitting beside it never run. One template gap in one
file therefore broke the whole install's options UI: the window opened and its category tree was
empty, three raises deep.

Fixed in the port: `CreateButton` builds the toggle itself when the template has none, in the shape
the Era child has, so `UpdateButton`'s Show/Hide and `Expand_OnClick` need no change. Measured
offline — `InterfaceOptionsFrame_OpenToCategory()` now builds the window with **0 errors** and
`AceGUI30TreeButton1` carries both `toggle` and `text`.

### A frame built from `UIPanelScrollFrameTemplate` or `SearchBoxTemplate` must be **named**

Both templates reach their own children through the frame's name, not through a parent key:
`ScrollFrame_OnLoad` is `_G[this:GetName().."ScrollBarScrollDownButton"]:Disable()`
(`UIPanelTemplates.lua:244`), and `SearchBoxTemplate`'s inline OnLoad is
`this.label = _G[this:GetName().."Label"]`. Passing `nil` for the name — which is free on Era, where
both carry `parentKey`s — makes the concatenation raise, on the reference client exactly as here.

Nine sites across the two ports did that: eight scroll frames (**every Cinematic options page**, via
the one `CreateScrollPage` helper) and two search boxes. The error is contained — our `CreateFrame`
catches a template OnLoad's raise and still returns the frame, as the reference's error handler does
— so nothing aborted; the pages simply came up **with no scroll bar** and the search boxes with no
label, and 40 lines went into the log every login. All nine are named now, the two helpers that run
many times from a counter.

This is not an engine gap: a 1.12 addon owes these templates a name, and the one addon that wanted
the whole surface without one is the port.

### `GetDebugName()`

Ours. The era's "what is this frame called" for a log line, and the one that answers for an
**unnamed** frame, which `GetName` cannot — which is exactly why an addon keeping a list of frames
reaches for it. `Cinematic/Frames.lua:3734` is `entry.name or entry.frame:GetDebugName()`, so
`/cine debug frame <name>` raised on the first unnamed row instead of printing the row asked for.
Built on all three method tables; the unnamed leg deviates in its fallback only, and
`tests/widget_surface.rs` carries the row that says so.

### `ClearOverrideBindings` and the five `SetOverrideBinding*` setters

Ours. 2.0's secure-binding layer: a second, unsaved binding table a frame owns, outranking the saved
one while that frame wants it. This client models only the saved table (`script/keybind.rs`), so the
five setters are **no-ops that say so once** through the script warning channel and
`ClearOverrideBindings` is a silent one — dropping a table that was never filled *is* nothing, and
warning there would fire on every `ClearRecast()`. Before this the clear was absent outright and
raised in grom's chat on every camera shot that ended (`Cinematic/Camera.lua:470`).
`compat/classic_api/override_bindings.rs`'s header lists what a real layer needs, and the
`SecureHandler*` half in `secure.rs` is the same table seen from inside a snippet.

### pfUI's two panel bars were not in Cinematic's fade list

`pfPanelLeft` and `pfPanelRight` (`pfUI/modules/panel.lua:675,712`) are the bars the panel widgets
sit *on*. The widgets were all listed and the bars were not, so CineMode faded the clock and the
gold and left an empty bar standing in each bottom corner — the bottom-right one is what grom saw.
Both added to the `pfuiPanels` row, with the four remaining `panel.lua` widgets
(`pfPanelBindLocation` and the three rogue counters).

### A minimap-button drawer only collects the minimap's **own children**

pfUI's `pfMinimapButtons` scans `FindButtons(Minimap)` and `FindButtons(MinimapBackdrop)`
(`modules/addonbuttons.lua`). Cinematic's button lives on `UIParent` and is placed by angle around
the rim, because the minimap shrinks to nothing while faded — so the drawer never saw it. The port
already had this case for EllesmereUI's drawer; pfUI's is the same shape, so the test became "is
there a drawer" rather than "is it EllesmereUI", and `ns.UpdateMinimapButton` hands the button over
on Core's scan if a drawer appeared after it was built (pfUI builds its panel a frame after login).
Measured offline: `CinematicMinimapButton`'s parent is now `pfMinimapButtons`.

## `namePlateUnitToken`, and the nameplate an addon can see but cannot identify

Second round of grom's 2026-11-02 session: **friendly nameplates switched themselves on whenever
CineMode started**, on a profile whose every friendly-plate box is unticked. Measured in the
harness, straight off his saved variables:

```
before Cinematic_Toggle():  nameplateShowFriends = 0
after:                      nameplateShowFriends = 1
```

That write is Cinematic's and it is deliberate (`Effects.lua`'s `FORCED_PLATE_CVARS`): outside
instances it switches **every** plate kind on so that visibility is decided by *fading* instead —
"fades can change in fights, plate settings can't". The design only works if the addon can then
look at a plate and say which kind it is, and that is where this client failed it.

**`plate.namePlateUnitToken` was not set on anything.** It is how every later-era plate addon gets
from a frame back to its unit — `plate.namePlateUnitToken or (plate.UnitFrame and
plate.UnitFrame.unit)` is the idiom, at six sites in `Cinematic/Effects.lua` and `PlateParts.lua`
alone. Without it an addon walking `C_NamePlate.GetNamePlates()` has a frame's rect and nothing
about its unit, so it cannot tell a friendly plate from a hostile one — and Cinematic, having just
switched them all on, faded none of them.

The token itself already existed: `script/nameplate.rs` has had the slot-bound `nameplate<N>` unit
tokens and the three plate events since the plate pool was built. The only missing piece was
publishing the slot's token **on the frame**, which `set_plate_unit_token` now does — set before
`NAME_PLATE_UNIT_ADDED` and cleared after `NAME_PLATE_UNIT_REMOVED`, so a handler for either event
reads the field the event is about, and a pooled frame reused for the next unit cannot answer the
departed one's token. Measured: a walked plate answers `nameplate1`, and `UnitName` of it answers
the unit.

The eight verbs the classification then uses — `UnitIsFriend`, `UnitIsEnemy`, `UnitReaction`,
`UnitIsPlayer`, `UnitCanAttack`, `UnitPlayerControlled`, `UnitIsUnit`, `UnitClassification` — are
all present, so the chain is whole. (The probe harness's synthetic plate units carry no reaction,
so the fade itself is not something the offline run can show; what it can show, and does, is that
the token is there and resolves.)

## Cinematic's own settings window: when nothing will host an addon's pages

1.12 has no Interface Options panel, so Cinematic's registration (`Options.lua:1012`) finds neither
`Settings.RegisterCanvasLayoutCategory` nor `InterfaceOptions_AddCategory` and registers **nothing**
— at 8.206 s, before any addon has loaded. A second later, two addons' bundled AceConfigDialog
copies define both globals with a 1.12 rewrite of their own, whose `InterfaceOptions_AddCategory`
wants an AceGUI widget and whose `InterfaceOptionsFrame_OpenToCategory` wants a path of strings
where the game's wants a frame. So by the time the player clicks, the globals exist, Cinematic's
`elseif` branch takes them, and the call raises on `tconcat` with a frame — with its pages in no
tree anyway.

Shipping an Interface Options system of our own does not resolve that on this install: the
registration half would work (ours would exist at 8.206 s) but the open half is replaced
afterwards, by load order, and nothing an engine does can stop an addon reassigning a global.

So the port grew the thing a 1.12 addon needs when no host exists: **a window of Cinematic's own**,
holding the same canvases the Settings panel would be handed, with their names down the left. The
switch is not "does the global exist" — by click time it does — but **"did a registration actually
happen"**, a `hosted` flag set in whichever branch ran at build time. With it false, `ns.OpenOptions`
opens Cinematic's window instead, in combat too (nothing here is a protected panel). Measured:
`/cine config` opens it with the ten top-level pages listed and the main page shown, 0 errors.

The general lesson for this client, which is not specific to Cinematic: **an addon that registers
options with a host and has no fallback is one stomped global away from having no settings UI at
all.** Shipping `InterfaceOptions_*` is still worth doing for the addons that have no window of
their own — it is on the list — but it cannot be the whole answer while any addon may redefine it.

## Two more addons' frames CineMode was leaving up

- **pfUI LocationPlus** (`Support/pfUI-locplus.lua`): the zone/coordinate panel by the minimap and
  the two data panels beside it. Everything hangs off `CentralZoneFrame`
  (`pfUI-locplus.lua:59`). Its own Advanced Frames row rather than a line in the pfUI file — it is
  a separate addon, and its panel is the kind of thing a player may want kept up.
- **pfQuest** (`Support/pfQuest.lua`): `pfQuestMapTracker` and `pfDatabaseQuestItemTracker`, on the
  Quest tracker row, exactly as the Questie file does it. No `own`/`hook`: pfQuest fades the
  *regions* inside its tracker (`tracker.lua:178`, `:373`) and never the tracker frame, so there is
  no second owner of the thing Cinematic writes.

## The realm's LibStub hardcodes `minor = 2`, so the first copy of a library wins outright

This one explains a class of failures, not one bug. `Interface\FrameXML\AIO\Dep_LibWindow-1.1\
LibStub.lua` is the realm's own, it loads **before every addon**, and it is the LibStub the whole
install runs on. Its `NewLibrary` has had the upstream minor-version parse replaced by a literal:

```lua
	function LibStub:NewLibrary(major, minor)
		assert(type(major) == "string", "Bad argument #2 to `NewLibrary' (string expected)")
		minor = 2                       -- upstream: tonumber(strmatch(minor, "%d+"))
		local oldminor = self.minors[major]
		if oldminor and oldminor >= minor then return nil end
```

So every library registers as minor **2**, every later copy is refused (`2 >= 2`), and **the first
copy of a library to load wins regardless of version**. Measured in the whole-corpus harness: all 22
registered libraries carry minor 2, and `NewLibrary("Probe", 41)` then `NewLibrary("Probe", 49)`
gives the second call nil.

The consequence that reached grom: three copies of AceGUI-3.0 are installed — two 1.12 backports at
widget-core minor 34 and OpenMapClassic's retail copy at 41. A backport's core wins by load order.
But widget **files** are separate files that never go through LibStub — `RegisterWidgetType`
compares widget versions itself — so the retail tree's widgets load and win. The install therefore
runs **newer widgets against an older core**, and the two disagree about what the core provides:

- `AceGUI.tooltip` is created by the retail core and by neither backport, so it was nil, and
  `AceGUIContainer-TreeGroup`'s `Button_OnEnter`/`OnLeave` raised on every category row the mouse
  touched (`attempt to index field 'tooltip'`, visible in grom's chat).
- `OptionsListButtonTemplate.toggle` is the same shape of disagreement one layer out, between the
  retail widget and this realm's 1.12 template.

Fixed in the port, where the odd copy is: when `NewLibrary` refuses this tree's AceGUI, it now
takes the library that *did* win and gives it the one thing this tree's widgets need of it. The
whole-corpus harness confirms `AceGUI.tooltip` is a real tooltip again and `SetOwner`/`SetText`/
`Show`/`Hide` all answer.

**The rule worth carrying:** on this client, "which copy of a library is newest" does not decide
anything — **load order does**. Before reasoning about a library's behaviour here, find the copy
that registered, not the copy with the highest version.

## `world map art:`: what the map's base art actually is, in every session's log

A player's report about how the map *looks* cannot be answered from this side. The offline addon
harness seats no renderer, the capture harness seats no UI or addons, and a login as anyone but the
player would kick them off their own account — so a full day of offline audit (art present and
correct, catalog right, canvas geometry right, overlay tiling arithmetic right, addon setup
complete) still could not say why grom's Dun Morogh map came up magnified, clipped and grey.

Every number that decides the picture *is* readable from the VM, so the client prints them once
per map change (`ui_world_map.rs`, `world map art:`): the detail frame's rect and effective scale,
the frame it is drawn into, then per tile its rect, the texture path it holds, and the **decoded
size of that file** — measured through a scratch texture with no size of its own, because the tile
declares 256x256 in `WorldMapFrame.xml` and would answer that whatever the file holds (this
install's art is a 512² upscale pack). A tile whose rect is not 256x256 at a 256 pitch, or whose
file is not the size the layout assumes, names the fault outright instead of being guessed at from
a screenshot.

It was behind `WOW_MAP_TRACE=1` at first, and that gate cost a round trip: the next report about
the map arrived without the line, and the only way to ask for it again was to wait for the player
to play again. It is always on now, one line per map change. **A diagnostic that a play report
needs is worth more unconditional than it costs in log lines** — the same lesson as the subsystems
that write nothing but `debug!`.

## The map, answered by its own trace: the stock art does not follow a resized detail frame

`WOW_MAP_TRACE=1` named it on the first run, in one line:

```
world map art: detail 1431x954 @(10,1122) scale 0.70 shown=1
  | 1 256x256 @(10,1122) file 512x512 | 2 256x256 @(266,1122) file 512x512 | ...
```

1.12's `WorldMapDetailFrame` is **always** 1002x668, so everything drawn into it is placed in
absolute pixels against that: twelve 256x256 tiles anchor-chained from its TOPLEFT (1024x768 of
art, the overhang clipped by the frame), each exploration overlay at the offset and size
`WorldMapOverlay.dbc` gives it, and the hover highlight likewise.

The canvas breaks that assumption the moment it sizes the frame to anything else, and it does:
`OnCanvasSizeChanged` falls back to the container's own rect whenever it has no art layer to read,
which is every moment the canvas has no `mapID` — including the blip through the world view that
the same log shows on every map open. The result is a **1024x768 sheet of art pinned to the
top-left of a 1431x954 frame**: 72% of the width, 80% of the height, and the rest of the map
drawing nothing. That is the grey grom reported, with the art magnified relative to what was left
of the frame, and no amount of offline auditing could see it because every number that was wrong
was a *runtime* number.

Fixed in `assets/ui/MapCanvas.lua`: the art is rescaled to whatever size the frame has, by the
same factor on each axis. The tiles need only their size set — 1.12's XML chains them
TOPRIGHT-to-TOPLEFT and BOTTOMLEFT-to-TOPLEFT, so resizing one moves the grid. The overlays carry
absolute offsets, so they are captured from the values the stock repaint last wrote (hooked on
`WorldMapFrame_Update`, the only moment those base values are readable) and scaled from that base,
so a second pass cannot compound. Measured: a 1431x954 frame now holds a 1462x1097 grid, which is
the same 1024/1002 and 768/668 proportion the reference frames.

Two smaller things fell out of it and are fixed with it:

- **The container resizing was not treated as a canvas size change.** The canvas was re-sized only
  when the map changed (`SetMapID`, `SyncFromSelection`), so a window resized while the map stayed
  put left the canvas at the old size. It now has an `OnSizeChanged` of its own.
- **A derived resize fires no `OnSizeChanged` here.** Measured: a child `SetAllPoints` to a parent
  that is then resized gets no event, and answers `0x0` until the layout pass. So the rescale
  takes the size its caller just set as an argument rather than reading the frame back — reading
  it would answer the old size.

**Harness note for the next person:** `addon_harness`'s `--tick` step calls `script.tick` but not
`script.resolve`, and `resolve` is what drains the layout pass's queued `OnSizeChanged`. So
`OnSizeChanged` never fires under `--tick` alone and it is not evidence of an engine gap; a
`--mouse` or `--plates` step resolves, and under those it fires normally.

## `SetParent` re-levels the frame and nothing under it, so a hosted page draws under its host

grom could read Cinematic's settings pages but not click them: everything on a page was dimmed to
about 40% and every click went nowhere, while the **first** page worked. Three measurements from
the screenshot he sent, before any code was read:

- The window's own title and close button read `(255,210,0)` and `(255,226,24)` — full brightness.
- Everything on the page read exactly `0.404 ×` its colour: white `(103,103,103)`, the gold page
  header `(103,84,0)` against a full gold of `(255,210,0)`, the checkbox tick `(103,103,13)`.
- A **nameplate** behind the window read `(103,103,103)`, and the same nameplate outside the
  window read `(255,255,255)`.

The page was being dimmed by exactly as much as the world behind the window, which is what it
means to be *under* the window's own backdrop rather than faded on top of it (fading on top would
composite over the dark backdrop and come out `(110,116,121)`, not neutral grey).

The cause is one line of the reference. `SetParent` (`0x76ab10`) sets the frame's strata to its
new parent's and its level to the parent's **+ 1**, and at `0x76ab65` it pushes `0` as
`SetFrameLevel`'s propagate argument:

```
mov edx,[esi+0x9c]      ; the new parent
mov eax,[edx+0xc4]      ; parent->level
push 0x0                ; propagate = 0  <-- children keep their levels
inc eax
push eax
call 0x76a4f0           ; SetFrameLevel(parent->level + 1, 0)
```

A script `SetFrameLevel` does the same (`0x774560` → `0x76a4f0`, propagate `0`, which stock
`BonusActionButtonTemplate` relies on). So **nothing in Lua moves a subtree's levels** — a frame
reparented into a window takes its new place alone, and everything under it stays where it was
built.

Cinematic's pages are built parentless (`CreateFrame("Frame", "CinematicOptionsPage"..n)`), so
their widgets sit at levels 1..20. Measured in the corpus harness, with the window hosting a page:

```
page1 after raise:  w=25 host=26 canvas=27 | subtree n=27   levels 25..40
Audio:              w=25 host=26 canvas=27 | subtree n=24   levels  1..20
UI Manager:         w=25 host=26 canvas=27 | subtree n=1352 levels  1..20
```

The window is at 25 because `SetToplevel` + the raise (`CSimpleTop::Raise`, triggered by Show and
by mouse-down) compacts the stratum and lands the window one above the top — and **DIALOG has 25
occupied levels on this install**, which is simply what a hundred addons come to. The first page
escaped because it was already attached when that raise ran, and a raise *does* carry a frame's
children with it (`set_frame_level(…, propagate = true)`). Every page attached afterwards is
attached to an already-raised window and lands 25 levels below it.

The hit test agrees with the draw order, which is the other half of the symptom:

```
fixed:   focus = <26x26 CheckButton, level 30>
sunk 27: focus = CinematicOptionsWindow  (900x620, level 25)
```

**The rule:** after reparenting a frame built elsewhere, shift its subtree by however far the
frame itself moved. Not to `parent + 1` per depth — that flattens offsets the page meant — but by
the delta, recursively, since `SetFrameLevel` will not do it:

```lua
local function ShiftLevels(frame, delta)
    for _, child in ipairs({ frame:GetChildren() }) do
        child:SetFrameLevel(child:GetFrameLevel() + delta)
        ShiftLevels(child, delta)
    end
end
```

and parent each page **once**, never `SetParent(nil)` between shows: `SetParent(nil)` resets the
frame to MEDIUM level 0 (`0x76aba3`/`0x76abac`) while its children keep the levels they now have,
so the next shift stacks on top of the last one.

This is not a benilla deviation — a reference client does the same thing — but it bites here and
not on Era for a measurable reason: **the number of occupied DIALOG levels.** On a stock install
the raise lands a window at 3 or 4 and a page built at 1..20 still covers it. At 25 it does not.
Any addon that hosts a foreign canvas is one crowded stratum away from this.

## A texture that does not resolve is invisible, and no Lua caller can tell

The same report carried "the map ... can't be resized right now". OpenMapClassic's map window has
two 20x20 resize grips in its bottom corners, and offline both are shown, mouse-enabled, at frame
level 9002, and take the cursor when it is put on them — they *work*. What they do not do is
appear:

```
texture miss: 'Interface\ChatFrame\UI-ChatIM-SizeGrabber-Up' does not resolve in the patch chain
texture miss: 'Interface\ChatFrame\UI-ChatIM-SizeGrabber-Highlight' …
texture miss: 'Interface\ChatFrame\UI-ChatIM-SizeGrabber-Down' …
```

The chat-IM size grabber arrived with the IM window in 2.0; `benilla-extract list` finds nothing
resembling it anywhere in this chain. So the grips were twenty pixels of nothing in the corners of
the map: reachable only by someone who already knew where to aim.

**And the addon cannot find this out at runtime.** `SetTexture` returns nothing on 1.12 and
`GetTexture` echoes back the path it was handed whether or not a file resolved — measured:

```
grabber: SetTexture→nil  GetTexture→Interface\ChatFrame\UI-ChatIM-SizeGrabber-Up
tooltip: SetTexture→nil  GetTexture→Interface\Tooltips\UI-Tooltip-Border
```

identical answers for a path that resolves and one that does not. (`SetTexture` returning `false`
on a miss is an Era-ism; two call sites in `OpenMapClassic/Map/Stitch.lua` already lean on it and
get `nil`, which is not `false`, so their fallbacks never run either.) A port cannot probe its way
out of this — it has to use art the chain actually holds, and the only instrument that names a
missing one is the client's own `texture miss` warning in the session log. **Read those warnings
after any port: each one is something a player is not seeing.**

The grips are drawn now the way 1.12 windows draw a corner grip — two nested squares of
`Interface\Tooltips\UI-Tooltip-Border` turned 45 degrees with the eight-argument `SetTexCoord`,
AceGUI's own sizer art, brightened on hover.

## `GetCursorPosition()` answered `0, 0` for every session there has ever been

Last round's grips were invisible but alive. Painting them did not make the map resizable, and
grom said so again. The grip's code is the universal idiom:

```lua
g:SetScript("OnMouseDown", function()
    local x, y = GetCursorPosition()
    start = { x = x, y = y, w = map:GetWidth(), h = map:GetHeight(), ... }
end)
g:SetScript("OnUpdate", function()
    if not start then return end
    if not IsMouseButtonDown("LeftButton") then Finish() return end
    local x, y = GetCursorPosition()
    local s = map:GetEffectiveScale()
    local w = math.max(MIN_W, start.w + (left and -(x - start.x) or (x - start.x)) / s)
    ...
end)
```

Stamp the cursor on the press, subtract it each frame, size by the difference. `Model::cursor_pos`
is read by `GetCursorPosition` in two places and **was written by nothing at all** — declared,
initialised to `(0.0, 0.0)`, and never assigned anywhere in the workspace. So every call of every
session answered the origin, every delta came out zero, and the window was re-anchored to its own
current size sixty times a second while the player dragged.

Nothing raises. Nothing logs. `Finish` sees a width that moved by less than half a pixel, decides
the drag was a click, and declines to save — which is exactly right for a click and indis­tinguish­able
from a drag that measured nothing.

This is not one addon's bug. The same four lines move a frame, drive a custom slider, draw a
selection box, place a world marker and resize a chat window; `IsMouseButtonDown` was already fed
from the host's own device state (`ui_script/input.rs`) and the cursor beside it was not. It is fed
now, in the same place and for the same stated reason — the pointer feed below it is skipped for a
cursor off the window and for a UI hidden by TOGGLEUI, and the reference answers through both.

**Units.** UI units, y-up from the bottom-left, undivided: `UIParent` is scale 1 in this client, so
the universal `x / frame:GetEffectiveScale()` lands in the frame's own units exactly as it does on
the reference. `script::tests::input::get_cursor_position_drives_the_drag_to_size_idiom` pins the
whole idiom end to end rather than the getter alone, because the getter answering *something* was
never the question.

## The later clients' per-kind nameplate CVars: a nil answer greys a whole row

> "I can't edit anything on the friendly npc nameplates in there amongst others"

Cinematic's Nameplates page asks before it offers:

```lua
function ns.HasPlateSettings(kind)
    for _, cvar in ipairs(PLATE_KIND_CVARS[UNIT_ROW_KIND[kind] or kind]) do
        if GetCVar(cvar) ~= nil then return true end
    end
    return false
end
```

`nil` is not "off" to an addon written for a later client — it is "this client has no such
setting", and the row goes grey. The session log named the whole set, one line each:

```
ui_script: unknown CVar 'nameplateShowFriendlyNPCs' (not host-registered) — ignored
ui_script: unknown CVar 'nameplateShowFriendlyPlayers' …
ui_script: unknown CVar 'nameplateShowEnemyPlayers' …            (21 nameplate rows in all)
```

The two rows that *did* work were the two whose `PLATE_KIND_CVARS` entry happens to name
`nameplateShowEnemies` or `nameplateShowFriends` — the only two nameplate CVars this client had,
because 1.12 has no nameplate CVar at all and those two names were borrowed from later clients to
persist its `[0xc4da34]` bitmask.

Twenty-one rows are registered now. Sixteen of them are live: friendly players, friendly NPCs,
hostile players, and the pets/guardians/totems/minions of each side — eight names on the friendly
side and four on the hostile one, each side driving **one** field, because a 1.12 object update
carries an owner and not a kind of owner, and because an addon that means "show them" writes the
whole set in one go (`Effects.lua`'s `PLATE_KIND_CVARS.FriendlyMinions`), so last-writer-wins is
what the caller meant. `nameplateMaxDistance` joins `NameplateRange` and `NP_NameplateDistance` as
a third name for the one reach.

Every one defaults `"1"`, the least-restrictive value, for the reason `NameplateRange` gives: the
two masters already decide whether plates show at all, and a refinement shipped off would take away
plates a player has today. They are paired against `VPlateMode::default()` in `cvars.rs`'s own
defaults test, the same pairing the derived-`Default` trap forced on `occlusion`.

**Five are registered and inert, and that is written on each row.** `nameplateShowAll` is `"1"`
because 1.12 plates whatever the masters allow whether or not you are fighting — "always" is
already what happens and there is no combat gate to switch off. `nameplateShowSelf` is `"0"`
because nothing here draws a plate over the player. `nameplateShowOnlyNameForFriendlyPlayerUnits`
and `nameplateForceShowUnitName` name a plate mode this client does not have. `nameplateShowEnemyMinus`
needs a creature's `Creature.dbc` rank, which the plate path never looks up — it reads reaction and
owner off the object update and nothing else.

Still nil, and so still greying their own rows elsewhere in that window: the sixteen later-client
`UnitName*` names (`UnitNameFriendlyPlayerName` and its family — this client has the four 1.12
ones), `raidFramesDisplayBuffs`/`Debuffs`, the six `floatingCombatText*` names,
`worldMapShowPlayerCoords`/`worldMapShowCursorCoords` and `cooldownViewerEnabled`.

## Putting an addon's own drawing in front of the real renderer

The map reports could not be answered from either harness, and the reason is worth writing down:
`addon_harness` runs the VM with no renderer, so it can say what a region *is* and never what it
looks like; the capture harness renders for real but is hermetic — `local_state::home` answers
`None` under `$WOW_CAPTURE`, so no config, no saved variables and **no addons**, which is what makes
a baseline comparable between machines.

So a stitched-map addon drawing its own art was unseeable without a server, and the only evidence
was a player's screen recording with no knobs on it. `WOW_CAPTURE_ADDONS=1` opts the player's addon
folder back in for one run — `ui_script::addons::root`, the single narrow exception, with saved
variables still out. `capture::fixtures` will also *ask* for a view through the addon's own
published API, retrying until the map is stitched:

```
WOW_CAPTURE=ui-worldmap WOW_CAPTURE_ADDONS=1 \
WOW_CAPTURE_MAP_ZOOM=8 WOW_CAPTURE_MAP_AT=0.7655,0.4942 \
WOW_CAPTURE_AGE=700 WOW_CAPTURE_OUT=/tmp/omc.png cargo run -q --release -p benilla
```

`scripts/visual.sh` never sets it, so no baseline sees an addon. The first shot taken this way
answered the open question outright: with OpenMapClassic loaded on its shipped defaults, this
client draws the stitched Dun Morogh map correctly — zone art, neighbours, labels, lore panel and
player dot — so what grom is looking at is not the art pipeline coming apart.

**Two limits, measured rather than assumed.** The zoom ask does not stick: shots at 8, 20, 24 and
48 came out byte-identical, because OpenMapClassic re-seats its own remembered view
(`reopenView`) after the window opens and `Glide` is travelling toward it. And the player's *saved*
settings — the window size and max zoom that his map is actually stuck at — cannot be reproduced,
because loading saved variables would also mean writing them back at exit, over a real player's
file. Both are why this instrument narrows the question rather than closing it.

## The map's Continent and Zone pickers were blank on the first open of a session

Found in grom's recording rather than reported: over Dun Morogh both dropdowns carry no text and
Zoom Out is dead; later in the same clip, over Elwynn, both read correctly. Reproduced offline:

```
addon_harness … --probe OpenMapClassic --eval 'ToggleWorldMap()' --tick …
  before open: zoneDD registered=nil
  right after open: zoneDD registered=1
  after open1: continent=[nil]
  after open2: continent=[Eastern Kingdoms] zone=[Alah'Thalas]
```

The realm's `WorldMapFrame.xml` fills them from exactly one place: the Zone dropdown's `<OnEvent>`
on `WORLD_MAP_UPDATE` (:321), which re-runs both pickers' initialisers and then
`WorldMap_UpdateContinentDropDownText`/`...ZoneDropDownText`. That dropdown registers the event in
its own `<OnShow>` (:318 — the realm commented the `OnLoad` out and moved it there), while
`WorldMapFrame`'s `<OnShow>` fires it through `SetMapToCurrentZone()` (:711). **A parent's OnShow
runs before its children's**, so a purely inline event is dispatched into a gap where its only
listener does not exist yet — which the `IsEventRegistered` pair above measures directly.

`SetMapToCurrentZone` now queues a second `WORLD_MAP_UPDATE` on the deferred lane as well as firing
the inline one. The inline fire stays: it is what repaints the detail tiles inside the OnShow rather
than a frame later (the world-map flash). Only this verb doubles up, and only this verb needs to —
`SetMapZoom` is a click on a map that is already open.

**The first attempt at this was thrown away, and why is the useful part.** It was pinned by a test
that opened the real map on the whole shipped interface and asserted the pickers filled — and that
test passed with *and* without the fix, because the stock interface's own ordering happens to be
fine and the symptom needs the addons. A test that cannot fail is not evidence. The pin that
replaced it asserts the engine half directly: a handler that registers *after* `SetMapToCurrentZone`
returns still receives the event. It answers 0 without the change and 1 with it.

## pfUI and OpenMapClassic were both managing the map window

pfUI's `modules/map.lua` is a window manager for the world map, not a skin: on
`PLAYER_ENTERING_WORLD` it makes `WorldMapFrame` movable, drags it, scales it on ctrl-wheel, fades
it on shift-wheel, re-points it to CENTER, sizes it to `WorldMapButton` plus chrome, and saves all
of it through its own `LoadMovable`/`SaveMovable`. OpenMapClassic does the same job with its own
title bar, grips and saved size.

Both write to the same frame, and OpenMap wins without meaning to: its `Hold` post-hooks on
`SetSize`/`SetWidth`/`SetHeight`/`SetScale`/`SetPoint` call `Apply`, which puts its own saved size,
scale and place straight back. Measured on grom's install, with his saved variables:

```
before:  frame 913x662 scale 1.00     (OpenMap's saved pair)
pfUI asks for:  1017x723 scale 0.70
after:   frame 1017x723 scale 0.70    (and the pickers fill on the first open)
```

So pfUI's map settings did nothing for a player running both, and the window ended up a size
neither addon chose — which is also why the pfUI control strip ("Switch to current zone", "Reveal
Unexplored Areas", both pfUI's) sat outside the window in the recording: it is anchored around a
frame pfUI never got to size.

Fixed in the port, not the engine: OpenMap stands down from the window when pfUI's map module is
active, exactly as it already does for Move Any (`Map/Window.lua`'s `theirWindow`, which was
`moveAny`). The guard mirrors pfUI's own — it declines when Cartographer or MetaMap is loaded — so
the two agree about who is in charge rather than each deciding alone. pfUI moves, scales and
remembers the window; OpenMap keeps the art and the view; OpenMap's size slider greys out, the same
feedback Move Any already gives.

**On whether to build this map into the client instead.** No: the addon's own art already draws
correctly here (see the capture above), and it is 13,118 lines of its own Lua, 2,257 lines of
generated data tables, 10,657 lines of bundled Ace3 and 67 MB of baked art across 211 files. A
native copy would buy no pixel this client does not already draw, would freeze at today's version,
and would break the integrations that exist *because* it is an addon — Questie and TomTom reach it
through `OpenMapAPI`. The work that pays is the other direction: every host-side gap it exposes,
like `GetCursorPosition`, is one that was breaking every other addon too.

## pfUI's saved position dropped the other end of the anchor, and the map went off the top

Pressing `M` played the open sound and put nothing on screen. The frame was there and it was fine:

```
MAP[1017x723 s=0.70 pts=1 L=82 B=2306 R=1099 T=3029 shown=1 vis=1 a=1.00]
```

Shown, visible, alpha 1 — and a bottom edge at 2306 in a space 2057 units tall (1440 px at the
frame's 0.70 scale), so the whole window sat above the top of the screen. The engine was doing
exactly what it was told: its anchor was `TOPLEFT → UIParent TOPLEFT, (82, 972)`, and a *positive*
y on that pair means "above the parent's top". A `SetPoint`/`GetPoint`/`StartMoving` round trip was
measured first and is faithful, so the lie was in the stored numbers.

**`pfUI.api.SaveMovable` kept three of `GetPoint`'s five values.** It stored `point`, `xpos` and
`ypos` and dropped `relativeTo` and `relativePoint`; `LoadMovable` then replayed them with the
three-argument `SetPoint(point, x, y)`, which means *the frame's own point against the parent's
same point*. That round-trips only for an anchor whose relativePoint already equals its point.

OpenMapClassic's does not. Its own saved window is a `point`/`relativePoint` **pair**, and the pair
it keeps is `TOPLEFT` → `BOTTOMLEFT`:

```lua
["window"] = { [1] = "TOPLEFT", [2] = "BOTTOMLEFT", [3] = 214.5, [4] = 792.5 }
```

So pfUI read a TOPLEFT-to-BOTTOMLEFT offset and wrote it down as TOPLEFT-to-TOPLEFT, moving the
frame by one full screen height on the next login. Measured directly, at scale 0.8 on a 1440-tall
screen: the old save displaces the frame by **1800 units**, which is 1440/0.8 exactly.

It only became visible when OpenMap stood down for pfUI (the section above). Before that, OpenMap's
`Apply` hook ran on every `SetPoint` and put its own saved place back, so pfUI's bad number was
written and then immediately overwritten — the symptom was latent for as long as something else
was fighting for the frame.

**Fixed in the port by measuring instead of copying.** `SaveMovable` now asks
`pfUI.api.AnchorOffsets(frame, point)` where the frame's own `point` sits relative to the *same*
point of the frame it will be restored against, in the frame's own units. What goes out is then
always in the convention `LoadMovable` reads it in, whatever anchor the frame happens to carry —
including one anchored to a third frame, whose `relativeTo` was being dropped too. Verified: all 27
combinations of the nine anchor points and three offsets round-trip with the frame unmoved, and the
mismatched pair moves 0.00 where it used to move a screen height.

Storing a fourth value (`relpoint`) was the other option and was rejected: `modules/marktracking.lua`
writes `anchor`/`xpos`/`ypos` straight into the table without going through `SaveMovable`, so a
stale `relpoint` would have been paired with fresh offsets — the same bug with a new way in.

**And a save already written is still poisoned**, so `LoadMovable` now judges the position it just
restored and falls back to where pfUI first saw the frame when the result is entirely off the
screen, writing that back so it heals once rather than every login. Entirely off, not partly: a
frame the user parked half off the edge is a choice, a frame with no pixel on screen cannot be, since
the drag handle that would bring it back is off the screen too. The test is arithmetic rather than a
read of the frame's rect, because this runs while the frame may still be hidden — the world map is —
and an unresolved rect answers nil.

## A seed described but not performed: the player's first buff of each session was swallowed

A Battle Shout rule in DoiteAuras showed "missing" while the buff was plainly up. The addon reads
the whole aura block once at `PLAYER_ENTERING_WORLD` and from then on keeps its table **purely**
from nampower's four self-aura events (`Modules/DoitePlayerAuras.lua:403-490` — `UpdateAuras` is
called nowhere else). Every link in the chain measured clean: `GetUnitField("player", "aura")`
answers a table, the arg vector matches what the handler reads (`arg3` spell id, `arg4` stacks,
`arg6` raw slot, `arg7` state), and every rank of Battle Shout resolves through both
`GetSpellRecField(id, "name")` and `GetSpellNameAndRankForId`.

The gap was in `ui_aura.rs`'s own arrival loop, and it had already been written down:

```rust
// The player is seeded here too now that it has events of its own: without this its
// first real edge would be swallowed as a first-time diff, which is one lost
// `BUFF_ADDED_SELF` per login.
if !debuffs.contains_key(&e) { … }        // ← seeds the HARMFUL half only
```

The comment describes a seed of the player's helpful half that the code never performed: it
destructured the guid away as `_guid` and touched only the debuff map. `own_buffs_seeded` was set
nowhere but in the edge loop, where an unseeded memo means first sight and fires nothing.

**Why one lost event does not heal.** A later cast of a buff that is still running refreshes its
slot with the same spell id, and that is not an edge this watch sees at all (see `AURA_ID_SPAN`) —
so nothing reports the aura again until it drops completely. A warrior's Battle Shout, re-cast while
it still has a minute to run, never drops. The buff read as missing for the rest of the session.

The pin asserts both halves, and the control is worth keeping in mind: with the seed removed the
first buff reports `[]` rather than a wrong value, which is why nothing in the log ever named it.

## pfUI: a config section `LoadConfig` adds does not survive a character that already has a config

`pfUI_config` is `SavedVariablesPerCharacter`. A new section added to `pfUI:LoadConfig()` appeared
as expected on a character with no config, and was **nil** on a real one — the saved table replaces
the one `LoadConfig` filled, and takes with it any section only `LoadConfig` knew about. The symptom
is an immediate raise in whatever reads it (`attempt to index field 'autofade' (a nil value)`), and
it reproduces only with `--saved`, which is the reason to run the harness both ways when a default
is what is being tested.

So `modules/autofade.lua` owns its own defaults and re-asserts them from
`PLAYER_ENTERING_WORLD`, which is the first point at which `pfUI_config` is certainly the table that
will be written back at logout. `pfUI:UpdateConfig` only fills what is missing, so saying it twice
costs nothing and the user's own values are never overwritten.

Worth knowing for the same reason: `C` is not a stable table. `pfUI.env.C = pfUI_config` is re-run
by `GetEnvironment()` every time a module is given its environment, so a module that captures `C`
(or a section of it) at load can end up holding a table nobody saves.

## The fade pfUI already had, pointed at the frames it never covered

pfUI has had mouseover fade for years — `pfUI.api.EnableAutohide(frame, timeout, combat)` parks a
frame at alpha 0, brings it to 1 while the mouse is over it, and with the combat flag holds it
visible from `PLAYER_REGEN_DISABLED` until the fight ends. Only two things reached it: the action
bars (`C.bars.barN.autohide`) and the four info panels (`C.panel.hide_*`). The minimap, the buff
rows, the unit frames and Location Plus's panels had no route to it at all.

`modules/autofade.lua` is that same call with its own switches, every one defaulting off, and a
*Auto Fade* page in pfUI's own GUI (this build does not ship a graphics or UI behaviour with no
control attached to it). Buffs and debuffs are deliberately separate switches: a debuff you cannot
see is a debuff you do not dispel.

One consequence to state rather than leave to be found: **with the unit frame switch on, two things
write one alpha.** pfUI dims a unit frame to 0.25 for an out-of-range target, and the autohide
`OnUpdate` writes alpha every 0.05 s, so range dimming stops carrying information while the fade is
on. That is inherent in fading a frame whose alpha already means something — the same shape as the
two window managers on the world map — and it is why the switch is per-target rather than one
master toggle.

## `SetClipsChildren`: the verb an addon asked for by name and was refused in silence

Era's map canvas is built on one verb this client did not have. `WorldMapFrame.ScrollContainer`
there is a plain `Frame` with `SetClipsChildren(true)`, and everything below it — the canvas, the
pins, whatever an addon hangs off it — is cropped to its rect.

`assets/ui/MapCanvas.lua` substituted a real `ScrollFrame` for it, because this client crops a
ScrollFrame's **scroll child and every descendant of that child** (`script/clip.rs`), in the draw
pass and the hit-test from one shared source. That covers the canvas. It does not cover a frame
parented to the *container*, beside the canvas — and that is a normal thing to do, because on Era
the container crops everything either way.

OpenMapClassic does exactly that, and says so:

```lua
-- (on the map's view, which clips them as the canvas does, not on the canvas: see Pin sets)
local view = parent:GetParent() or parent
pinRoot = CreateFrame("Frame", nil, view)
pinRoot:SetAllPoints(view)
if pinRoot.SetClipsChildren then pinRoot:SetClipsChildren(true) end
```

The `if` is the whole problem: the verb was absent, the call was skipped, and the pin layer was
cropped by nothing at all. Measured on grom's own config, map open on Dun Morogh — the container
sits at `L=1151 R=2153`, and its seventeen direct children span **`L=-765 R=2153`**, about 1900
units off the left edge with nothing to stop them.

Now implemented as a real frame flag (`clips_children`), with `SetClipsChildren` /
`DoesClipChildren` and the `clipChildren` XML attribute, and `effective_clip` intersects the rect
of every **ancestor** that sets it, alongside the ScrollFrame rule it already had — so the two nest
and compose. An ancestor and not the frame itself: the verb clips a frame's *children*, and plenty
of stock art overhangs its own frame on purpose.

`MapCanvas.lua` now also sets it on the container, so a layer parked there is cropped whether or
not its addon thought to ask.

**Not yet shown end to end.** This is a measured gap with a measured fix and a test whose control
fails, but the screenshot that started it has not been reproduced offline: a capture renders this
map correctly with and without the change, because the capture's view is not the view grom's
session was in. The pin layer was definitely drawing uncropped; whether it is the whole of what he
sees is still open.

## A capture can now be pointed at a player's own saved variables

A capture is hermetic — `local_state::home()` answers `None` under `$WOW_CAPTURE`, so no config, no
saved variables, no addons — and that is what makes a baseline comparable between machines.
`$WOW_CAPTURE_ADDONS=1` already opened the addon folder back up.

The gap that cost a long detour here: with addons but no saved variables, a capture renders an
interface **nobody is configured to be looking at**. The world map came out correct in a capture
while being wrong on grom's screen, because no addon had been told to take the window over.

`$WOW_CAPTURE_SAVED` closes it, and doubles as the identity, because a capture never logs in and
`pfUI_config` is `SavedVariablesPerCharacter`:

```
WOW_CAPTURE_SAVED=1                 account-scope files only
WOW_CAPTURE_SAVED=C_Thun-Gromgosh   account and that character's
```

Off by default and never on for a baseline.

## `C_Spell.CancelSpellByID` stopped a cast, so right-clicking a buff never took it off

1.12's buff bar cancels with `CancelPlayerBuff(index)`. pfUI replaces that bar, and its buttons
cancel with `C_Spell.CancelSpellByID(this.spellId)` on a right click (`modules/buff.lua:153`,
behind `RegisterForClicks("RightButtonUp")`).

This client answered that verb with `SpellStopCasting` and nothing else — right for a cast, and
for a buff button it meant nothing was in flight, nothing happened, and no error either. Grom had
never once been able to right-click a buff off on this client.

It now looks for the id among the player's own auras first and queues it on the same
`CMSG_CANCEL_AURA` path `CancelPlayerBuff` and `CancelUnitBuff` use, behind the same
`cancel_authorized` gate — so a buff the reference refuses to drop is still refused, and a debuff
is still not cancellable this way. Only with no such aura does it fall through to stopping the
cast. `CancelSpellByName` keeps the cast-only path: it is handed no id, and `model.casting` carries
none either, so there is nothing to match against.

## Two writers on one alpha, again: the unit frame that strobed

The first cut of `modules/autofade.lua` pointed `EnableAutohide` at the unit frames. The player
frame then flickered several times a second.

`pfUI.uf:RefreshUnitState` is the authority on a unit frame's alpha — `alpha_visible`,
`alpha_offline`, `alpha_outrange` — and it reasserts that value the moment anything else moves it.
The autohide's own `OnUpdate` writes alpha every 0.05 s. Two writers, one value, each undoing the
other: the same shape as pfUI and OpenMapClassic both owning the world map window.

The fix is not to win the race but to stop having one. The fade now goes **through** that
authority: a factor per frame, applied by scaling the three `alpha_*` fields for the duration of
one refresh, with pfUI doing the `SetAlpha` as it always did. Measured: forty back-to-back
refreshes hold at one value instead of oscillating. It also composes, which the first cut could
not — an out-of-range target still dims *and* fades, where a second writer could only overwrite.

The four info panels moved onto the same page at the same time, the bottom-right one
(`pfUI.panel.right`, over the right chat frame) included. Those have had a fixed two-second
autohide on pfUI's Panel page for years; the Auto Fade page drives the same frames on the user's
own timeout, and hands one back rather than switching it off when the Panel page still wants it.

## The map art was scaled by the canvas while living in the detail frame

"Textures are not where they should be", and still wrong with the map addon switched off — which
is what made it ours. His own session log had both states, 1.4 seconds apart, same map, same frame:

```
251.4s  detail 1431x954  tiles 366x366  at 387, 752, 1118, 1484   (1431/1002 = 1.428, correct)
252.8s  detail 1431x954  tiles 256x256  at 387, 643,  899, 1155   (the XML's raw size)
```

The stock art is twelve 256x256 tiles laid 4x3 in a `WorldMapDetailFrame` the realm's XML declares
as 1002x668 — they overflow it by 22x100 on purpose, and that is faithful. `MapCanvas.lua`'s
`ScaleDetailArt` rescales them whenever the frame is not that size.

It was being told the **canvas's** size, by the one caller that knew a size at all
(`OnCanvasSizeChanged`), on the assumption that the detail frame is `SetAllPoints` to the canvas.
1.12's own windowed mode breaks that assumption: `WorldMapFrame_Minimize` sets
`WORLDMAP_WINDOWED_SCALE` (0.7) on `WorldMapDetailFrame` and on `WorldMapButton`, and insets the
frame to `TOPLEFT 15,-33`. The same screen area is then a different number of units in each —
grom's trace reads `detail 1431x954 scale 0.56` inside `WorldMapCanvas 1002x668 scale 0.80`.

Scaled by the canvas's number, every tile came out 1.43x too small: the art covered 1024x768 of a
1431x954 frame and the rest showed bare parchment, with the exploration overlays scaled to match
and landing nowhere near their terrain.

**The detail frame's own size is the authority** — the tiles are its children — so that is what is
read now, with `GetLeft()` first to settle the layout, because the size is derived and an unforced
read answers the size from before the last change. The caller's `w`,`h` stay as the fallback for
the case that cannot be measured at all.

Reproduced and controlled in the harness, with the windowed scale applied as the stock code
applies it:

```
fix:      detail 1416x921 scale 0.49 | canvas 1002 scale 0.70 | tile 362, should be 362 -> OK
control:  detail 1416x921 scale 0.49 | canvas 1002 scale 0.70 | tile 256, should be 362 -> WRONG
```

The control's 256 is the number his log recorded.

**A dead end worth recording**, because it looked right twice: the first fix cached the last size
the canvas passed and preferred it over reading the frame. That is backwards — the cached canvas
size is the wrong quantity, not a stale copy of the right one. The second tried converting canvas
units to detail units by the effective-scale ratio; it came out 366 against a true 362, because
`Minimize` also insets the frame, so the two are not related by scale alone. Only the frame's own
measured size is right.

## A capture now honours which addons the player turned OFF

`$WOW_CAPTURE_SAVED` reaches the enable-state file as well as the saved variables, so a capture
reproduces the addon set the player actually has. The report that needed it was "I turned the map
addon off to test and it is still wrong" — without it a capture loads every addon in the folder,
which cannot answer that at all.

## 1002x668 is a contract, and the canvas was counting the windowed scale twice

The previous section fixed the twelve detail tiles and was the wrong shape of fix. grom's next
report — "the map still paints the revealed stuff in the wrong spot" — came with a screenshot that
names the real fault without any code being read: **Coldridge Valley is drawn twice**, once by the
base art where it belongs and once, smaller and up-and-left, by the exploration overlay, with
pfQuest's pins riding the wrong copy. Both axes solve to the same origin, the detail frame's own
top-left, at k = 0.700.

0.700 is `1002/1431`, and 1431 is what `WorldMapDetailFrame` measured at in his session log.

### Why the frame was 1431 units wide

1.12's windowed map shrinks its art by putting `WORLDMAP_WINDOWED_SCALE` (0.7) on
`WorldMapDetailFrame` **and** `WorldMapButton` (`WorldMapFrame.lua:205-208`). There the window is a
fixed sheet and scaling those two frames is the only way to make the art smaller inside it. Under
the canvas the container already carries the window's size, so that 0.7 is a second layout
authority on the same rect — and because the canvas `SetAllPoints`es the frame, the half nobody
wanted comes back as **unit size**: 1002 / 0.7 = 1431.4. Same screen rect, described in a different
number of units.

Everything placed in absolute pixels inside that frame then lands at 0.7 of where it belongs. The
stock exploration overlays and the hover highlight are placed that way; so is **every 1.12 map
addon's art**, because `WorldMapDetailFrame` is where a 1.12 map addon puts its layers. pfUI's
reveal is one `SetPoint("TOPLEFT", "WorldMapDetailFrame", "TOPLEFT", tile.offsetX, -tile.offsetY)`
per tile (`pfUI/modules/mapreveal.lua:157`), raw, like everyone else's.

`ScaleDetailArt` could never have fixed this, and that is the lesson worth keeping: **a
compensation can only reach the children it knows the names of, and the children it does not know
the names of are the whole point.** The frame's size is a contract, not a size.

`WorldMapButton` was the same bug wearing a different coat. It keeps its XML 1002x668 and anchors
to the frame's TOPLEFT, so with 0.7 on it and 1431 units of art beside it **the map's mouse surface
covered 70% of the map** — click-to-zoom, the hover highlight and every projection through
`WorldMapButton_OnClick`'s own width were reading a rect the art had outgrown. That is the "map
scroll is being really weird" in the same report.

### The fix

`SeatOnCanvas` in `MapCanvas.lua`: the canvas is the only layout authority, so both frames go to
scale 1, the frame fills the canvas and the button is given the art's rect. Re-run after
`WorldMapFrame_Minimize`/`Maximize`, the only two writers of that scale, and from
`OnCanvasSizeChanged`, the only place the rect changes.

The button gets an **explicit size** rather than `SetAllPoints`, and that is not a style choice:
`WorldMapButton:GetSize()` is read by addons — pfUI sizes the whole map window from it
(`pfUI/modules/map.lua:111`, `wmWidth + 15`) at `PLAYER_ENTERING_WORLD` — and a derived size
answers 0 until the layout settles.

Measured through `addon_harness --probe-all --saved`, windowed, with a probe texture pinned at
1.12's own (500, -300):

```
control: detail 1416x921 scale 0.700 | button 1002x668 scale 0.700 | tile 362x353
         pin lands at (1181.3, 705.6); 1002x668-space says (1282.6, 649.8)
fixed:   detail 1002x668 scale 1.000 | button 1002x668 scale 1.000 | tile 256x256
         pin lands at (1278.9, 658.8); 1002x668-space says (1278.9, 658.7)
```

and the same through the renderer, two captures of his own configuration differing only by this
change: **the base art is pixel-identical and every pin moved.** 1431 x 0.49 and 1002 x 0.70 are
the same pixels, so nothing about the picture changes except that the units inside it are 1.12's
again.

### Why neither harness had seen it

`WORLDMAP_WINDOWED` lives in `benilla-config/saved-variables.lua`, which a capture did not load, so
every capture opened the **maximized** map — the one mode in which the frame's scale is already 1
and the bug cannot appear. `saved_variables_path` now goes through `saved_home`, like the addon
files and the enable state, and `WOW_CAPTURE_SAVED=<Realm>-<Character>` reproduces
`detail 1431x954 scale 0.70` exactly as his log recorded it.

A hazard came with it, since fixed: a capture run with `$WOW_CAPTURE_SAVED` **wrote saved
variables back at exit**, over the player's own files, with a fixture character's state — a
capture logs in as nobody. Three of grom's files came back changed from one run, his pfUI chat
scrollback among them. The shutdown tail now returns before any of the four writes when
`$WOW_CAPTURE` is set (`ui_script::lifecycle`): `$WOW_CAPTURE_SAVED` points the *reads* at a real
configuration and the writes stay pointed at nothing. Verified by md5 across a run.

### Still open, measured rather than guessed

The art is a few pixels outside the window's left edge and about 13 past its bottom. The canvas
container keeps 1.12's **maximized** chrome offsets (`WorldMapPositioningGuide TOP -502,-69`),
which are computed against a fixed 1024x768 guide; windowed, the guide is stretched to the window
and `-502` stops meaning "centred". For his 1017x723 window that is 6.5 px of left margin instead
of 10 and a container bottom 13 px past the frame's.

Not fixed here, and the reason is that the faithful answer is worse than the bug: 1.12's windowed
anchor is `WorldMapFrame TOPLEFT 15,-33` at scale 0.7, which would fill 70% of his window, because
pfUI sizes that window from the **unscaled** `WorldMapButton` — it is written for the maximized
map and he is running the windowed one. Flipping the map to maximized is the one-click test of
that reading.

## No scrollbar in the interface had a thumb anything could anchor to

grom: "half of the info on the right is out of the frame" about the character panel. It was not
out of the frame. `BCPPFUIStatsContent` is 699 tall inside a 451-tall scroll frame, with a
scrollbar and a scroll range of 228 — the information was behind a scrollbar he could not see,
could not grab, and had no reason to think was there.

A Slider's thumb texture had **no resolved rect**. Measured, with his own addons loaded:

```
bar       16x419  L=487.0 B=881.0
realthumb 16x16   L=nil   B=nil
pfUIthumb  8x8    L=nil   B=nil      <- pfUI's own knob, anchored to the thumb
anchored-to-thumb 0x0     L=nil      <- a fresh texture, same anchors, same answer
```

The rect was only ever computed inside the **draw** pass (`extract`'s thumb branch, from
`slider::thumb_rect`), never published, and the region sweep skipped the thumb outright: it
carries no anchors, because its slider places it, and anchor-less regions are not layout inputs.
A thumb that draws but has no rect is invisible for exactly as long as nobody anchors to it —

and pfUI anchors to it. `SkinScrollbar` clears the stock knob's texture and hangs its own off the
thumb's two corners (`pfUI/api/ui-widgets.lua:813-820`). Stock knob blanked, replacement
unplaceable: **every pfUI-skinned scrollbar in the interface was a bare track**, which is a scroll
frame that silently cannot be scrolled. The character panel is where he noticed; the Cine settings
page he reported two rounds ago is the same fault.

### What it took

Three things, because the thumb had fallen out of the layout at three separate points:

1. **The roster.** `if data.anchors.is_empty() { continue; }` in the region walk — the thumb is
   anchor-less by construction, so it never entered the sweep. It is on the roster now.
2. **The prune.** `region_resolved.retain(…)` drops unanchored regions, which would have taken
   the rect back off the thumb the moment the sweep gave it one.
3. **The node hash.** The incremental pass re-hashes only the ids a write *named*, and seeds only
   those whose hash moved — "a named write that did not move the hash seeds nothing". The thumb's
   hash is over its anchors, size and measured extent, and a `SetValue` moves none of them, so a
   named touch alone changed nothing. The slider's `(vertical, fraction)` is now part of that
   hash, for thumbs only, and `Slider:SetValue`/`SetMinMaxValues`/`SetValueStep`/`SetOrientation`
   and the drag name the thumb through `touch_layout_region`.

`WOW_LAYOUT_VERIFY=1` caught stage 3 outright — it panicked with "an INCREMENTAL layout pass
disagreed with a full derivation" — which is exactly what that gate is for and the reason the
first two stages alone looked like they had worked.

**The draw pass still computes its own rect, and that is deliberate.** `extract` takes `&self` and
cannot resolve, so a `SetValue` with no resolve behind it must still draw the thumb where the
value now is; the published rect is for `GetLeft` and for anchoring, and is refreshed on the next
resolve, which the client runs every frame. Two call sites of one formula, like the StatusBar fill
beside it. Reading the published rect in `extract` instead broke
`slider_thumb_draws_at_value_fraction_along_the_track`, which is the test that says so.

Measured after, on the same scrollbar: thumb at the track top for value 0, and for value 200 of
0..228, `thumbB=930.49` against 881 + (1 − 200/228) × (419 − 16) = 930.5 by hand, with pfUI's
replacement knob 4 px inside it.

## The map window has two layouts, and the canvas only knew one

grom pressed the maximize button and "it got worse, doesn't go back to what it was". Both halves
are one bug: the canvas container was anchored once, at build, to `WorldMapPositioningGuide TOP
-502,-69` — 1.12's **maximized** anchor, against a guide that is a fixed 1024x768 frame.

1.12 lays the map art out twice and the two have nothing in common:

| | window | art anchor | art size |
|---|---|---|---|
| `WorldMapFrame_Minimize` | 720x521 | `WorldMapFrame TOPLEFT 15,-33` | 1002x668 at scale **0.7** |
| `WorldMapFrame_Maximize` | the whole screen | guide `TOP -502,-69` | 1002x668 at scale 1, inside the fixed 1024x768 guide, `BlackoutWorld` around it |

So maximize left the art a 1002x668 patch in a full-screen window, and minimize put the window
back at 720x521 with the art still where the maximized sheet had it.

Read as **insets** rather than as the one size each produces — 15/4/33/20 windowed, 10/12/69/31
maximized — the same two numbers reproduce 1.12 exactly at 1.12's sizes and do the obvious thing
at any other, which matters because pfUI resizes the window to `WorldMapButton`'s size plus its own
chrome (`pfUI/modules/map.lua:111`). That is also the answer to the left-edge bleed left open in
the previous section: it was the maximized `-502` being read against a guide stretched to a
1017-wide window, so the art started 6.5 px in instead of 10.

Two consequences had to follow it:

- **The zoom ladder's floor was the constant 1**, and the comment there said why: the canvas is
  sized to the art layer and the container *was* the rect that layer filled, so 1 was the whole
  map by construction. The container is the window's content area now, so the floor is measured
  (`GetFitScale`) — and comes out exactly 1 when the window is 1.12's own size.
- **A view outside the new ladder is pulled onto its nearest end.** `ZoomIn`/`ZoomOut` walk the
  ladder by value, so a scale outside it cannot be climbed back onto by scrolling. Both ends
  happen: a window that grew raises the floor, and a canvas addon that replaces the ladder
  wholesale lowers the ceiling — OpenMapClassic's stitched world is reached by zooming out far
  past this file's own scale 1, so its entire ladder sits below ours. Measured with OpenMap
  loaded: `minZoom=0.0125 maxZoom=0.899 current=1.0`, a view above its own ceiling.

The no-art-layer fallback changed with them: the canvas used to take the **container's** size when
a map had no art layer, which was safe only while the container was 1002x668. It is 1.12's own art
rect now in every case, and the fitted floor is what keeps it visible in a smaller window.

## A canvas addon's zoom ladder, and the scale that was set before it existed

`MapCanvasScrollControllerMixin:OnLoad` seeds `currentScale = 1`, and `CreateZoomLevels` is the
documented extension point a canvas addon replaces **wholesale**. OpenMapClassic's ladder is 27
steps from **0.0125 to 0.899** — its whole range below this file's own 1, because its stitched
world is reached by zooming *out* far past a single zone. Measured with it loaded:

```
zoom: fit=1.0000 min=0.0125 max=0.8990 cur=1.0000 levels=27
```

The canvas sat above its own ceiling, and `ZoomIn`/`ZoomOut` walk the ladder **by value** — the
first step above or below the current scale — so from 1.0 `ZoomIn` found nothing at all. The clamp
is in `ClampZoomToLevels`, called from `GetCanvasScale`, because `CreateZoomLevels` is exactly the
function the addon will have replaced.

### Where OpenMapClassic actually stands, measured

With it enabled and the map open, the canvas subtree holds **808 textures, 263 shown, 166 with a
resolved rect**, spanning roughly 4600x3270 canvas units of a 1002x668 canvas — and that is only
the part built so far, because the stitch is lazy per zone. Its ladder's floor of 0.0125 implies a
world about **80 000 units wide**: 1002 / 0.0125. So what a player sees is a correct crop of a
world far larger than the canvas, at whatever scale the view is on — which is why grom's
screenshot is a band of zone art with grey around it rather than misplaced art.

The Era map tree underneath it answers correctly, which rules out the obvious suspects:

```
children of 947: 2
  1414 Kalimdor         rect=0.0888,0.4002,0.0791,0.8695  art=1002x668
    zone 1440 Ashenvale rectOnParent=0.4176,0.5743,0.3313,0.4879
  1415 Eastern Kingdoms rect=0.6238,0.9232,0.0269,0.8713  art=1002x668
```

`C_Map.GetMapArtLayers` answers a constant 1002x668 for **every** map, which is faithful for 1.12
— every zone, continent and world sheet is 1002x668 of art in twelve 256 tiles — but it is the one
number OpenMapClassic's stitch is built on (`Map/Stitch.lua`'s `ArtSize`), together with
`GetMapRectOnMap`. That is where the next session starts.

## Two port edits to BetterCharacterPanel

Mirrored at `Addon_Ports/bettercharacterpanel_port/`, both one-liners, both the addon's own bug:

- **`skins/paperdoll/BetterCharacterPanel-paperdoll-pfUI.lua:127`** — `SetCustomPositionCloseButton`
  indexes `BCPPFUIUnifiedBackdrop` unguarded, where line 121 guards the same global three lines
  up. FrameXML's own `ToggleCharacter` runs `ShowUIPanel(CharacterFrame)` — and so
  `CharacterFrame_OnShow`, and so this — **before** `CharacterFrame_ShowSubFrame`, and the
  backdrop is built only in `OnPaperDollShow`. So the first character-panel open of every session
  raised, on any 1.12 client; it healed a moment later when `OnPaperDollShow` built the backdrop
  and called `ChangeFrameValues` again. It was the only runtime error in grom's whole session log.
- **`BetterCharacterPanel-paperdoll.lua:581`** — `SetMinMaxValues(0, contentH - frameH - 20)`. The
  stats content is 699 in a 451 window, so the range has to be 248 and the bar stopped at 228:
  twenty units of the last card that no amount of scrolling could reach. The engine's own
  `GetVerticalScrollRange()` answers 296 here and is not wrong — it measures the scroll child's
  whole **subtree** (`0x786e30` → `0x786f80`), and the cards' pfUI shadows hang past
  `contentFrame:SetHeight(yOffset)`. The edit keeps the addon's own measure and drops only the
  fudge.

- **A third, after grom said what he wanted**: the stats column stood 46 units proud of the panel
  at the top and 46 at the bottom, because `BCPPFUICharacterInformationFrame` is
  `PaperDollFrame:GetHeight() + 19 - padding` = **522** while `BCPPFUIUnifiedBackdrop.backdrop`
  — the panel a player can see — is `512 - 10 - 72` = **430**. `PaperDollFrame` is `setAllPoints`
  to `CharacterFrame` in the realm's own XML, so the 512 it derives from is right and this is the
  addon's own arithmetic. He asked for the overflow to be put **inside** the window rather than
  for the window to grow, which is one anchor: the info frame is pinned to the backdrop's own top
  and bottom. Nothing is lost, because the scroll frame is two-corner anchored to it — measured
  after: window 359, content 699, needs 340, bar reaches 340.


## What OpenMapClassic is for, and where ours stands

Two recordings, side by side, are what finally made the target concrete, and it is worth writing
down because it is not "a map addon with extra buttons".

**The target** (`HOW_openmap_should_work.mkv`, a retail-era client): one continuous stitched world
on a single canvas. The wheel runs from the whole of Azeroth, through a continent with its ocean
and neighbours drawn, into a zone, into a city, into a dungeon floor, with no mode change and no
seams — zones shaded by level, the sea responsive at the border, a search box and a quest/zone
list down the right, and an options page for how much detail each zoom shows (minimap detail up
close, minimaps in the gaps, caves underground, icon sizes, a frame-rate cap).

**Ours** (`Openmap_NOW.mkv`): the structure is alive and the art is not. Navigation works — the
breadcrumb coordinates track the cursor across `Dun Morogh 44.2, 53.6` → `Badlands 63.3, 23.5` →
`Grim Reaches`, the Zone Lore panel follows the zone, the "Find me" tooltip comes up, zooming out
crosses zones. At the **continent** step the art draws correctly. Everywhere between zone and
continent, the canvas is grey.

Grey, specifically, is "the tile files were never asked for". OpenMapClassic loads a zone's art
lazily: `PlaceTiles` stores `tex.omFile = file` instead of setting it (`Map/Stitch.lua:345`), and
`ShowZone` only queues a texture when

```lua
near and drawn and inside and (detailLive or Live.seen) and tex.omFile and not tex.omQueued
```

where `inside = inView[mapID] == true`, and `inView` is written by `S.Cull(u0, v0, u1, v1)` —
which is fed, through `Close.lua`'s `S.SetView`, from **our** canvas:

```lua
local u, v = ToWorld(mapID, sc:GetCurrentScrollX(), sc:GetCurrentScrollY())
S.SetView(u, v, sc:GetWidth() / 2 * pu, sc:GetHeight() / 2 * pv, zoom * DetailK(), zoom)
```

with `PerPx`/`DetailK`/`FitPx` all over `S.Size()`, which is `C_Map.GetMapArtLayers(947)` =
1002x668. So every number that decides whether a zone's files are wanted comes from four of our
verbs — `GetCurrentScrollX`/`Y`, `GetCanvasScale`, the container's size — and from one art size
this client answers as a constant.

One thing on that path is already fixed: the canvas was sitting at scale **1.0 while OpenMap's
whole ladder is 0.0125 to 0.899**, so the view was outside the ladder before a wheel was touched.
That is the previous section.

The next step is to instrument `inView` and `cullBox` against those four verbs on a real open, and
find which of them hands OpenMap a view box no zone is ever inside. This is a feature, not a
defect — it will take its own session, and saying otherwise has not served anybody.
## The stitched world: a map's rect on another map describes **art**, not a click box

grom sent two recordings — OpenMapClassic as it ran here, and what it is supposed to be — and the
second is the whole point of the canvas: one continuous world where the wheel runs from Azeroth,
through a continent with its ocean and neighbours, into a zone, into a city, with no mode change
and no seams. Ours navigated correctly and drew grey between the zoom steps.

### What the grey was

`C_Map.GetMapRectOnMap(child, parent)` was answering, for a continent on the world sheet, the
**world-level click box**: `map_proj::continent_sheet_rect`, built from the `WorldMapContinent`
tile bounds, which trace the *landmass*. That is the reference's own `0x4a5d00` and it is exactly
right for what 1.12 uses it for — a click at world level picks the first continent whose box holds
it, and the two boxes are disjoint for that reason.

It is the wrong answer for art. A continent's map is a 1002x668 **sheet** with the landmass inside
it and ocean around; its footprint on the world sheet is just the land. Measured:

```
                      click box            art rect
Eastern Kingdoms      300 x 564 px         792 x 528 px
Kalimdor              312 x 528 px         828 x 552 px
```

Every 1.12 `WorldMapArea` rect is 3:2 in yards, because every map sheet is 1002x668 of art — so a
map's rect on a 1002x668 world sheet has to come out 3:2 as well. The click box is 0.355 of that.

A zone's rect on its **continent** was already right (an un-lerp of yard rects, which preserves
shape), so the error entered once, at the continent-to-world link, and then multiplied into every
zone through it:

```
Dun Morogh on the world:   42 x 79 px   (aspect 0.53)   ->   110.8 x 73.9 px   (aspect 1.500)
```

A stitched world built on the first number draws Dun Morogh's 1002x668 art into a box a third as
wide as it should be. Its neighbours land on top of each other or nowhere, the view at any zoom
covers a sliver, and everything outside that sliver is canvas — the grey.

### The fix

`map_proj::continent_art_rect`: the continent's own `WorldMapArea` rect carried through
`world_uv`, the same projection a *position* on it takes. `WorldMapContinentView` now carries both
— `world_rect` (the click box, unchanged, still what the world-level click reads) and
`world_art_rect` — and the Era map graph, which is what `C_Map.GetMapRectOnMap` publishes, is
built from the art one. Every caller of that verb is placing art inside art.

The two art rects overlap mid-ocean where the click boxes do not. That is a true fact about this
data, and the module header already said so.

Measured after, through the whole graph: Eastern Kingdoms, Kalimdor, Dun Morogh and Elwynn Forest
all come out at aspect **1.500**. Rendered: the zone view draws Dun Morogh with its neighbours
stitched in around it and no grey; zoom 3 is Eastern Kingdoms with its zones fading in; zoom 1 is
the world sheet, both continents, the whirlpool and the sea monsters. The stock 1.12 map with
OpenMapClassic excluded is unchanged, which is the control that matters.

### Three instruments this needed, all kept

- **`$WOW_CAPTURE_EVAL=<lua>`** — a chunk run in the capture's own VM **at the shutter**, its
  answer logged as `capture eval:` lines. A capture is the only harness with both a renderer and a
  player's interface and it had no way to be asked anything: every question about a shot had to be
  answered by looking at it. Reads only — anything the chunk *creates* is a frame too late to be
  in the image.
- **`$WOW_CAPTURE_EXPLORED=all|none`** — the ui-worldmap fixture seeds alternating explore bits,
  so about half of every zone reveals. A stitched map draws a zone's art only where the player has
  been, which makes "half the map is grey" and "the map is broken" the same picture until it is
  pinned. It was not the cause here, and ruling it out took one run.
- **A missing UI texture now says so.** `report_missing_texture` names each path once, capped at
  64. A texture whose file is not there drew nothing and said nothing — the same shape as a
  guarded call that does nothing. It is what ruled out the other hypothesis: OpenMapClassic's
  source references thirty texture families and this install ships nine, so "the art is not
  installed" looked certain from a `grep` — and a real render asked for **zero** missing files,
  because the families it does not ship are ones this Era port no longer draws (`PlaceLand`, for
  one, is dead code here). The static read would have been published as the cause.

### What is still rough, and whose it is

At the mid zooms the zones come in as rectangles rather than blending, and there are seams where
two zones meet. That is the baked composite the upstream build ships and this one does not
(`MapZones/`, "every zone map composited onto the world ... in 512-px tiles", generated by the
addon's own `tools/map-preview/render.py`). It is art, not geometry, and nothing this client does
can conjure it.

## Seven of the client's own map textures never decoded

With the stitched world's geometry right, the render reached further and the new missing-texture
warning named five files on one shot:

```
Interface\WorldMap\BurningSteppes\RUINSOFTHAURISSAN4
Interface\WorldMap\BurningSteppes\BLACKROCKPASS4
Interface\WorldMap\BurningSteppes\MORGANSVIGIL4
Interface\WorldMap\BurningSteppes\PILLAROFASH4
Interface\WorldMap\Redridge\LAKEEVERSTILL6
```

They are all in the chain. `RuinsOfThaurissan4.blp` is 404 bytes and `LakeEverstill6.blp` is 276 —
**sliver tiles**, the last column or row of an exploration overlay, a few pixels wide. A sliver
that uses a handful of colours stores a **short** colour map and ends, and the BLP parser demanded
the nominal 256 entries and refused the file. A refused decode is a quad that draws nothing, so
the only symptom was a hole in a zone's revealed art — indistinguishable from not having explored
it, which is why it had never been reported.

The palette is now read as "as much as the file has", and an index past the end is transparent
black, which is what an unused index means. `every_world_map_texture_in_the_chain_decodes` walks
the whole folder: **3553 textures, 7 failures before, 0 after.** It fails on the old decoder,
which is the only reason to trust it.

## The deep zoom: the minimap over the map

"Zoom in all the way into the minimap mapped out over the map" was one of the two things grom
named. OpenMapClassic already has the mechanism for a client without FileDataIDs — `/omc tilemode`
picks between `fdid` (Forever's numeric ids) and `twm`, which asks for
`textures\Minimap\<folder>\map<col>_<row>`. This install ships **10,884** of those. `/omc status`
on the fdid default reports `terrain sample summary: loaded YES=0 NO=8`, which is what a client
with no FileDataIDs has to report.

Switching it raised:

```
Close.lua:196: bad argument #1 to `pairs' (table expected, got nil)
```

`local lodPieces, lodPool, wantedLOD` is declared at line 212 and read by `S.ResetMinimapTiles` at
196. Lua binds a name at compile time, so inside that function the three resolved to the
**globals** of those names — nil — and every call raised. Its only two callers are `/omc tilemode`
and `/omc layer close|lod`, so the one switch this client needs could not be thrown. An upstream
bug; the port edit moves the declaration above the function.

Two port edits, both mirrored at `Addon_Ports/openmap_port/`:

- `Map/Close.lua:194` — the declaration moved above its use.
- `Map/Close.lua:26` — `minimapTileMode` defaults to `"twm"`. Not a preference: `fdid` cannot
  resolve a tile on a client that has no FileDataIDs. The blend itself stays off by default,
  which is upstream's choice (`/omc minimap on`).

Captured at zoom 40 with the blend on: the minimap's own terrain draws through the map's
parchment, roads and ridges and all, under the zone's labels.

### A second slot on the capture harness

`$WOW_CAPTURE_SETUP=<lua>` runs at the **first aging frame**, early enough to change a setting,
open something or create a frame and still have the scene settle around it. `$WOW_CAPTURE_EVAL`
keeps the shutter, where a read and the pixels it explains come from the same frame. The deep-zoom
shot needed the first: the tile mode has to be switched before anything draws, and a chunk at the
shutter is a frame too late to appear in the image.

### Carrying the switch to a save that already exists

The default only reaches a fresh install. grom's `OpenMapClassic.lua` pins
`["minimapTileMode"] = "fdid"`, and a saved value wins over a default, so the change would never
have reached the one person it was made for. OpenMapClassic has a migration hook for exactly this
(`Core.lua:255` calls `mod.Migrate(saved)` before the defaults fill), so the port edit adds one
more entry beside its own six: a one-shot flip of `fdid` to `twm`, flagged so an explicit
`/omc tilemode fdid` afterwards is respected. Verified: his saved file reads `twm` after a load.

### The ladder, end to end

Driven through `WorldMapButton`'s own wheel handler, thirty clicks out and forty back in:

```
start         scale=1.0000
30 wheel out  scale=0.0330   <- the ladder's floor, the whole world
40 wheel in   scale=2.3734   <- its ceiling
ladder 0.0330 .. 2.3734 over 27 steps
```

Both ends reachable, which is what "scroll all the way out to the world map and all the way in to
the minimap" asks for. Captured at zoom 1, 3, 9 and 40 with grom's own settings and no setup
chunk: the world sheet with both continents, Eastern Kingdoms with its zones, Dun Morogh with its
neighbours stitched in, and the minimap's terrain drawn through the map.

## The rectangles: a 1.12 zone sheet is opaque, and Era's is not

With the stitch's geometry right, what was left at the zone zooms was hard rectangles. Measured
rather than guessed, with OpenMapClassic's own `/omc layer` switches as the bisect: turning
`baked` or `gaps` off changed nothing (neither draws on this build), turning `zoneart` off took
them all. So the rectangles are the per-zone sheets.

`PlaceBase` masks a zone's sheet to its land and says why: *"Full C_Map zone textures include
parchment borders and painted sea; without a land mask they draw as overlapping rectangles."* The
mask comes from `ZoneMask`, which answers only for ids in `S.ZoneMaskIDs` — the contiguous Classic
range **1411–1452**, forty zones. On this realm that leaves **thirty-four** without one: every
city, the dungeons, and every zone the realm added of its own (Gilneas, Hyjal, Alah'Thalas,
Tel'Abim, Grim Reaches, Thalassian Highlands, Northwind, Balor, Gillijim's Isle …).

Cities are already handled — the code declines to draw one with no outline mask, naming Stormwind
and Ironforge. The zones are not, and Gilneas is the clearest case: its whole 1002x668 sheet draws
over Silverpine, painted sea, "THE GREAT SEA" lettering, compass rose and a torn parchment border
and all.

### Why the feather was off, and why it belongs on here

`PlaceBase` takes a feather for exactly this and the zone walk passes `nil` for it, behind
`(not era) and FEATHER`. The reason is sound on Era: a `C_Map` zone texture there carries a
transparent surround, so a feather would do nothing. **It is not true of this client.** Measured
on the realm's own art: `Interface\WorldMap\AlahThalas\AlahThalas1.blp` and its siblings are alpha
255 across every texel. A 1.12 sheet is an opaque rectangle that paints its own sea.

So the port passes the feather. `PlaceBase` prefers the land mask when there is one, so the forty
masked zones are untouched — measured, 0.57% of pixels moved in a Dun Morogh view, all of it at
the edges where a neighbour now fades. Gilneas loses its border and blends into Silverpine.

### Generating the feather, and what was *not* generated

`scripts/make-map-feather.py` writes `MapFeather`, `MapFeatherThin` and `MapFeatherWide` as
256x256 uncompressed 32-bit TGA, the format the shipped masks use. A feather is a smoothstep ramp
in from each edge — upstream's own NOTICE calls these "generated from noise" rather than cut from
art, so this reproduces them rather than imitating an artist.

A per-zone **land** mask is a different thing and was deliberately not attempted. Upstream bakes
those by classifying painted sea against land by colour, and on this art the two do not separate:
sampled on the Gilneas sheet, a sea patch reads `R−B +28` and a land patch `+34`, overlapping
across the whole zone. The realm's own `<Continent>.zmp` is authoritative about territory but is
128x128 over a continent — the largest zone on Azeroth owns 169 cells, about 13x13, which is a
28-px block on a 256 mask. Either route would be a guess dressed as art. The feather is not: it is
the mask the addon already asks for.

## Stormwind, Ironforge and Darnassus drew nothing at all

The city branch declines to stitch a city with no traced outline, and says so by name: *"Stormwind
/ Ironforge / Darnassus have no mask — avoid hard boxes."* `MapCityMask/` ships three, for
Orgrimmar, Thunder Bluff and Undercity. So zooming into the Alliance capitals showed the zone's
own painting of them and never their own map.

The worry is right and the remedy was already to hand. `PlaceBase` takes the outline and the edge
feather **in the same argument** — the city branch passes `MapCityMask\<id>` as the `feather` —
so a city with no outline can go through the slot its outline would have used. A feather is the
answer to a hard box. The three capitals now draw, blended into their zone: captured at zoom 30,
Stormwind's districts, harbour and Valley of Heroes, feathered into Elwynn.

### The traced outline was attempted and rejected, with a number

A city mask is "where the sheet has content, not blank parchment", which separates far better than
sea-against-land does — and unlike that case there are **three shipped masks to validate
against**, which makes it a fitting problem rather than a guess. So it was fitted: local-contrast
detail, threshold, close at quarter scale, largest connected blob, holes filled, dilate, blur,
swept over threshold x closing x blur.

The best it reached was **IoU 0.58** against the three traced masks, and the failure is not in the
number — it swallows the sheet's own torn frame and decorative corner, because a city sheet is
busy right out to its border where Orgrimmar's is mostly blank parchment. A 0.58 hull shipped as
if it were a trace would be a guess wearing an artist's clothes. The feather claims nothing it
cannot show.

## A third of OpenMap's options raised on open

"Are the buttons and options actually working?" is a different question from "do they render",
and the answer was no. Rendering them was never enough to tell: `OpenMapMenu` opens 500x500 with
104 frames and 49 placed labels, and the **Look** tab still died on click:

```
Map/Panel.lua:1084: attempt to call method `SetEnabled' (a nil value)
```

`SetEnabled` is the later-era replacement for 1.12's `Enable`/`Disable` pair and this client
already composes it — on **Button, CheckButton, EditBox and LootButton**. It was deliberately
withheld from a **Slider**, and the reason is written down in `widget_surface.rs`: addons
duck-type on the enabled family to tell a control from a bar.

The reason doesn't survive contact with the call. What addons duck-type on is the *trio*
(`if widget.IsEnabled then`), that is what `tests/slider.rs` pins, and the trio is still absent —
`SetEnabled` is beyond 1.12 by construction, so putting it on a Slider invents no 1.12 behaviour.
What forces it is that OpenMapClassic calls it **unguarded**, on every options row that carries a
condition, so a nil method took the whole tab with it.

On a Slider it writes the mouse: input refused, art **not** greyed, which 1.12 has no slot for —
the caller dims it itself on the line below (`f:SetAlpha(on and 1 or 0.5)`). The argument goes
through `GetBoolOrDefault` rather than Lua truthiness, because DoiteAuras writes
`SetEnabled(ok and 1 or 0)` (`Modules/DoiteEdit.lua:6246`) and **0 is truthy in Lua** — read that
way, every control the caller meant to switch off would come back on.

Both options tabs now open and are complete, sliders and all — Deepest zoom, Icons from, Map size,
Minimap detail from, strength and opacity, each with a thumb, which is the slider-thumb fix
earlier in this file arriving somewhere visible.

### A count that was wrong until it was checked

`grep -c "SetEnabled("` over the addon folder answers **39, across five addons**, and that number
is useless: AdvancedTradeSkillWindow2 and SoftSpoken define *their own* `SetEnabled` — a local
function in one, a module method in the other — and SoftSpoken's slider row is fully guarded
(`if slider.SetEnabled then … elseif slider.Enable … elseif slider.EnableMouse`). The real
unguarded widget calls are OpenMapClassic's three and DoiteAuras' two. It was briefly written down
here that this was also the cause of SoftSpoken's blank settings page. It is not, and that page is
still open.

## The blank SoftSpoken window was sitting on the map, and the realm's own LibStub put it there

The section above ends saying SoftSpoken's blank settings page "is still open". It is closed now,
and it turned out to be the same defect as *"none of the map clicks do anything"* — one frame
causing both.

### What was actually over the map

Driving the real pointer at the middle of the map (`--click`, `--drag`) reached nothing: a hook on
`WorldMapButton`'s `OnMouseDown` counted **0** hits, although the button was shown, mouse-enabled,
and its screen rect held the point. A Lua walk of every visible mouse-enabled frame whose screen
rect contains that point answered with exactly **one** frame, and it was not the map:

```
mouse-enabled frames over (1143,856): 1
  <unnamed under UIParent>   Frame   lvl=100  strata=FULLSCREEN_DIALOG  700x500  parent=UIParent
```

700x500 at `FULLSCREEN_DIALOG` is AceGUI-3.0's default `Frame` container. Its regions named it:
a `Close` button, the title `SoftSpoken Stories`, and **empty content**. The blank login popup was
a full-size invisible-looking dialog parked over the centre of the screen, swallowing every click
meant for the map underneath. Both of grom's reports were one frame.

`hit_test_name` had been printing `<nothing>` for that point the whole time. That is the probe's
blind spot, not a client fault — it returns `None` for an unnamed frame, and this frame has no
name. **Ask what holds the point, not what it is called.**

### Why the window was left shown

`SoftSpoken_Stories/Options.lua:357` builds it inside a `pcall`ed step:

```lua
RunOptionalStep("AceGUI options frame", function()
    self.frame = AceGUI:Create("Frame")      -- AceGUI shows a container on acquire
    AceConfigDialog:Open("SpokenQuests", self.frame)
    self.frame:SetLayout("Fill")
    self.frame:Hide()                        -- the LAST line
end)
```

`AceGUI:Create` shows the container, and `Hide()` is the final statement. Anything that raises in
between leaves a shown, empty, screen-covering window and records the reason where nobody looks —
`VoiceOver.Options.initializationErrors`. Reading that table gave the real error in one step:

```
AceGUI-3.0.lua:282: attempt to perform arithmetic on local `argc' (a string value)
```

### The realm's LibStub hardcodes every library to minor 2

`AceGUI-3.0.lua:282` is `WidgetBase.Fire`, and the live copy was **MasterTradeSkills'** — Ace3v,
minor 34 — although OpenMapClassic ships minor **41**. Every library in `LibStub.minors` read `2`.
That is not a bug of ours. `Interface\FrameXML\AIO\Dep_LibWindow-1.1\LibStub.lua`, listed by the
realm's own `FrameXML.toc:162` and therefore loaded before any addon, ships this:

```lua
function LibStub:NewLibrary(major, minor)
    assert(type(major) == "string", "Bad argument #2 to `NewLibrary' (string expected)")
    minor = 2
```

Upstream reads `minor = assert(tonumber(strmatch(minor, "%d+")), …)`; 1.12's Lua 5.0 has no
`strmatch`, and whoever packaged the AIO transport "fixed" the line by nailing the value. So
**every library registers as minor 2, and the first copy of each to load keeps it** — later,
higher copies get `oldminor >= minor` and are refused.

Widget *types* are a separate registry: `RegisterWidgetType(name, ctor, version)` compares real
versions, so OpenMapClassic's modern widgets (`Frame`=30, `TabGroup`=38, `TreeGroup`=49) **do**
replace Ace3v's inside the Ace3v core. The result is an old core hosting modern widgets, and the
two disagree about one argument:

| | signature | a tab click sends |
|---|---|---|
| Ace3v | `Fire(self, name, argc, a1…a10)` | `Fire("OnGroupSelected", 1, value)` |
| modern | `Fire(self, name, ...)` | `Fire("OnGroupSelected", value)` |

The modern widget's first payload value lands in `argc`, and `argc+3` raises on a string.

Finding this took four wrong turns worth recording, because each looked like a client bug: a
verbatim replica of the file registers correctly; `strfind(34, "(%d+)")` coerces the number and
captures `34` exactly as the reference does; the function's `getfenv` *is* `_G` and every global in
it is the right one; and a known-good `NewLibrary` installed on the live table stores the right
value. The function was simply not from the file it looked like it came from. **A Lua function
will name its own file if you make it raise** — `pcall(f, nil, "X", 5)` answered
`Interface\FrameXML\AIO\Dep_LibWindow-1.1\LibStub.lua:26`, and that ended the search. `debug` is
absent here, so forcing a raise is the way to ask.

### The port edit

`WidgetBase.Fire` in both Ace3v copies (MasterTradeSkills, SoftSpoken_Stories) now shifts a
non-numeric count into the payload and counts what arrived. Every Ace3v caller passes a number, so
a non-number is unambiguously a modern widget's first argument; the shift gives up the tenth slot,
which no AceGUI widget reaches. Ace3v's own callbacks take `(widget, event, argc, value)` —
`GroupSelected(widget, event, _, uniquevalue)` in its `AceConfigDialog-3.0` — so a computed count
is exactly what they want, and the modern widgets become correct callers rather than tolerated
ones.

With that in, `initializationErrors` is **0**, the window is `shown=0` at login, nothing covers the
map, and a real `--drag` pans it. The settings window opens with its real tabs — Audio, General,
Voice Packs, Profiles — and clicking them switches pages with no raise.

### The same trap again, one library down: `CallbackHandler-1.0`'s own `Fire`

A session logged `...ills\lib\CallbackHandler-1.0\CallbackHandler-1.0.lua:113: attempt to perform
arithmetic on local 'argc' (a boolean value)`, and the shape is the one above with a different
library. `WidgetBase.Fire` is the *widget* side; `registry:Fire` is the *callback registry* side,
and only the first was shifted.

Four copies of `CallbackHandler-1.0` are installed. Three are Ace3v (MINOR 6:
MasterTradeSkills, SoftSpoken, UnitXP_SP3_Addon) with `registry:Fire(eventname, argc, a1…a10)`;
OpenMapClassic's is modern (MINOR 8) with `registry:Fire(eventname, ...)`. `LibStub.minors` reads
2 for every library, so the first copy to load wins outright, and alphabetical load order makes
that MasterTradeSkills'. OpenMapClassic's `API.lua:27` then fires modern-style through an Ace3v
registry:

```lua
local function Fire(...) if events then events:Fire(...) end end
...
mod.OnStitchedChanged = function(on)
	on = on and true or false
	if on ~= wasStitched then Fire("OpenMap_StitchedChanged", on) end   -- API.lua:162
end
```

`on` lands in `argc`, and `Dispatchers[argc+1]` at `:113` raises on a boolean. **Not a verb of
ours**: no engine call is anywhere in that chain, and the reference client raises here too, off the
same realm `LibStub`. The blast radius is OpenMap's whole published callback surface, not one
event: `OpenMap_ViewChanged` passes a 0..1 fraction where the count belongs, so `Dispatchers[u+1]`
is nil and that one raises on the *call* instead of the add, and the two dungeon-map events pass a
table. No addon can follow OpenMap's map at all — which is the feature `API.lua`'s header
advertises to Questie, TomTom and the gatherers.

**Fixed caller-side, in `API.lua`, and the choice is the interesting part.** The callee-side edit
is tempting — shift a non-numeric `argc` down and count what arrived, once, and all three Ace3v
copies are covered. But those three copies live in *MasterTradeSkills*, *SoftSpoken* and
*UnitXP_SP3_Addon*: third-party addons in the player's own folder, which he updates. A fix there is
a fix that disappears, and patching a stranger's vendored library is the opposite of the thing this
whole document is for. `OpenMapClassic` is ours.

The objection to caller-side was that a caller cannot know which registry it got. It can: ask.

```lua
local probe = {}
local reg = CBH:New(probe, "RegisterCallback", "UnregisterCallback", "UnregisterAllCallbacks")
local seen
probe.RegisterCallback(probe, "OpenMapAbiProbe", function(_, v) seen = v end)
reg:Fire("OpenMapAbiProbe", 7)
fireTakesArgc = seen ~= 7
```

A *number* is fired so neither ABI can raise on the probe itself: Ace3v reads 7 as a count and
hands the handler seven nils, the modern one hands it the 7. Probed rather than read off `MINOR`
because the minor number is the thing that has already lied — `LibStub.minors` says 2 for
everything. Then `Fire` adds `select("#", ...)` or does not.

Measured in a capture that registers a real callback and then moves the view: **5 `OpenMap_ViewChanged`
callbacks delivered, `0.700, 0.460, 12.00`**, where before the fix the same probe got none and the
log carried the raise. The one remaining `argc` line in that capture's log is the probe's own
answer, `argcAbi=true`.

### Two more defects it was hiding

Opening all three registered options tables (`MasterTradeSkills`, `OpenMapClassic`,
`SpokenQuests`) found two failures that had been unreachable behind the first one:

- **`issecretvalue`** — OpenMapClassic's vendored modern `AceGUIWidget-Heading.lua:33` calls it
  bare. It is a recent retail global that neither 1.12 nor this realm has, so it raised on the
  first heading drawn. The addon's *own* `Core.lua:159` already guards it
  (`issecretvalue ~= nil and issecretvalue(v) or false`); the widget now guards it the same way.
  Guarding the caller beats inventing a client global for a feature this client does not have.
- **`string.split` answered a table.** Ace3's `AceConfigDialog-3.0` and its `TreeGroup` both spell
  it `("\001"):split(uniquevalue)` — delimiter on the left of the colon — and got a table, so
  `tconcat(path, "\001", 1, i)` raised `invalid value (table) at index 1`. The clobber was
  `function string:split` in **BigWigs' `Plugins/SpellRequests.lua:172`**, which answers a table
  and reads subject and delimiter the other way round. Nothing in BigWigs ever called it; pfUI
  names this exact override in `api/api.lua:97` as its reason for not delegating. Removed there,
  and `string.split = strsplit` added to the client's beyond-1.12 string family, which is the same
  function with the same argument order.

All three windows now open clean: MasterTradeSkills 4 labels (its real first page), OpenMapClassic
**83**, SpokenQuests 6. Session errors across the whole folder: **0**.

### The harness was lying about panning

Before any of this, `--drag` reported that the map would not pan while calling
`ScrollContainer:OnMouseDown("LeftButton")` by hand panned it correctly. `Step::Drag` moved the
cursor eight times and **never advanced a frame**, and a canvas pans from its `OnUpdate`, which
reads the live cursor. With a tick per move the same drag walks `0.5000,0.5000 →
0.7582,0.3073 → 0.5080,0.5161`, and `0.7582,0.3073` is exactly what hand-driving produced. A
gesture instrument that does not tick measures nothing: **the frame between the moves is the
gesture.**

## The buttons you could click but not see, and the wheel that moved one rung

grom, 2026-11-04: *"Some of the buttons are still not working … I still can't see any buttons or
settings, but I can find some of them invisible and use them … scroll is not working correctly,
like it will only scroll very little out unless I point my mouse on the far right side of the map,
and will only very little scroll in period."*

Three separate causes, two of them in the addon rather than here.

### The rail tabs were never dressed, because the file that dresses them is not in the release

`Map/Panel.lua`'s `RailTab()` builds a tab out of four textures — `bg`, `hover`, `selected` and
`icon` — and gives none of them an anchor or a texture. The function that does both,
`mod.FaceSideTab`, ships in `Map/Dungeons.lua`: a file this release of OpenMap Classic does not
include and whose name does not appear in its `.toc`. Panel.lua guards the call
(`if mod.FaceSideTab then`), so with `tabRail` on — which is what grom's saved settings carry —
the rail is built, its tabs are sized, placed on the map's edge and take clicks and tooltips, and
**draw nothing at all**.

Measured on the live interface, with a probe that prints each region's anchor count beside its
rect:

```
btn1 … size=40x42 points=1 RIGHT->WorldMapScrollContainer.BOTTOMRIGHT(+0,+65)
   r1 Texture layer=BACKGROUND shown=1 NIL-RECT points=0 tex=nil
   r2 Texture layer=HIGHLIGHT  shown=1 NIL-RECT points=0 tex=nil
   r3 Texture layer=OVERLAY    shown=0 NIL-RECT points=0 tex=nil
   r4 Texture layer=ARTWORK    shown=1 NIL-RECT points=0 tex=nil
```

`points=0` is the whole diagnosis: not an anchor that failed, an anchor that was never set. The
button's own rect resolves, which is why the hit test finds it — **a frame can be in the hit chain
and emit no quad at all**, and that pair is what "invisible but I can use it" means. A region dump
that prints only `IsShown()` and the texture path cannot tell the two apart; print
`GetNumPoints()` beside the rect.

The port supplies the missing function as `Map/SideTabs.lua` (one `.toc` line after
`Map\Panel.lua`), in the addon's own visual language: `Tile()`'s boxed face, a one-pixel edge that
`SetLit` tints, the action button's square highlight and the checked glow. `b.boxed` is set there
rather than in `RailTab` so `SetLit` only reaches for a backdrop once there is one.

### An icon the client does not have reads back nil, and that is the feature test

The OpenMap tab itself stayed a blank box after that, because it asks for
`Interface\Icons\Achievement_Zone_EasternKingdoms_01` — a retail icon, **ABSENT from this whole
patch chain** (`chain_report`: 0 copies). The addon's own `Look()` has a fallback path, but it
keys on `SetTexture` answering `false`, which is retail's contract; ours answers `1` or **nil**,
which is 1.12's own (`0x79bb40`, `(nil) | (number)`, and `reference/1.12-shapes.tsv` agrees).

What settles it without a list of which icons exist: **a texture whose file did not load reads
back `GetTexture() == nil`**, live, because `Model::texture_probe` judges the path at
`SetTexture` time. So `if not b.icon:GetTexture() then b.icon:SetTexture(FALLBACK) end` is a tab
asking about itself, and it covers any favourite whose icon is as retail as the OpenMap tab's.
Note that this only holds where a probe is installed: offline (the harness) `SetTexture` answers
nil for everything and the read-back keeps the path, so a fallback driven off *the return value*
would replace every icon on the rail. The read-back does not have that failure mode.

### The wheel: a notch stepped from the easing scale, so notches did not accumulate

`ZoomIn`/`ZoomOut` walked the ladder from `GetCanvasScale()` — the **live, easing** value.
`currentScale` closes about 63% of the gap a second (`SCALE_RATE`), so the notch after the first
re-read a scale that had barely moved, found the same rung still under it, and re-set the target
it already had. Driven at grom's own window size with his addons loaded:

```
ladder steps=27 lo=0.0330 hi=2.3734 current=1.0000 target=1.0000
wheel -1 ×4 at the map's centre → target 0.9030, 0.9030, 0.9030, 0.9030   (ONE rung)
wheel -1 ×2 at the far right    → target 0.9030, 0.9030                   (none)
```

`GetZoomStepScale()` now steps from `targetScale`, so notches accumulate and either end of a
27-step ladder is reachable. Covered by
`map_canvas_tests::wheel_notches_accumulate_while_the_zoom_is_still_easing`, which reads
`(4.0, 4.0, 4.0)` without the fix and `(4.0, 3.0, 2.0)` with it.

The same measurement **rules out the position dependence**: the wheel's target over the map's
centre and 19 px from its right edge is the same frame both times (`WorldMapButton`, level 3,
topmost wheel-enabled hit), because `wheel_target` walks past frames that take no wheel the way
the reference's `0x7664f0` does. What looked like "it only works on the far right" was the one
rung arriving late.

### pfQuest's minimap icons did not fade with the minimap

1.12's `SetAlpha` (`0x76a690`) writes the raw value to the frame **and every descendant**, with no
draw-time product, so pfUI's fade on the minimap holder does reach pfQuest's pins — they are
children of `Minimap`, which `pfQuest/map.lua:232` takes as its draw layer. But pfQuest reasserts
its own alpha on every pin on every update (`NodeAnimate` eases each toward `defalpha`), so the
fade is overwritten within a frame.

`pfUI/modules/autofade.lua` now ties them the way it already ties the unit frames — *through* the
addon rather than against it. A pin's `SetAlpha` records what pfQuest asked for and applies
`asked × factor`; its `GetAlpha` answers what pfQuest asked for, so NodeAnimate's easing runs
entirely in pfQuest's own numbers and never sees the factor. The factor is `pfUI.minimap`'s own
live alpha, which is what makes the tie to the minimap structural rather than configured:

```
minimap 1.00 → pin wants 1.00 raw 1.00
minimap 0.25 → pin wants 1.00 raw 0.25
  … 40 rounds of pfQuest's own Animate(.., 1, ..) → wants 1.000 raw 0.250   (no fight, no drift)
minimap 1.00 → pin wants 1.00 raw 1.00
```

### Still open: the zone art at middle zoom

Not reproduced. `unexploredMode = "reveal"` is **not** the cause — the same view captured with
the fog `default` and `reveal` is pixel-indistinguishable — and switching `lod`, `close` and
`zoneart` off one at a time changed nothing in a capture either (those take a rebuild the slash
command alone does not force). What a capture cannot reproduce is which zones the player has
actually explored, and that is the one input the complaint turns on.

## The map's mouse surface shrank with the zoom, and four things fell through the hole

grom, 2026-11-04, after the rail tabs came back: *"still can't drop a pin like intended … scroll
is better but feels pretty slippery, like scrolls past where I stop scrolling, and my arrow does
not stay where it should on scroll … drag on the map is weird, sometimes its panning the map as
it should and sometimes its grabbing and moving the whole window, this should only happen on the
borders."*

### One cause behind the drag and the pin: `WorldMapButton` is pinned to the canvas child

The canvas was built with the container taking no mouse at all, on the stated reasoning that
1.12's `WorldMapButton` "covers the same rect and is above this in the tree, so a mouse-enabled
container here would never see a press anyway". That holds at rest and stops holding the moment
a canvas addon scales the canvas: the button is **inside** the child, so it scales with it.
Measured at the world view with OpenMapClassic driving, at grom's own 2560x1440:

```
container SCREEN L=695 R=1396 B=552 T=1020      (701 x 468)
child     SCREEN L=1242 R=1265 B=926 T=942      (23 x 16)     scale 0.033
```

A 23x16 mouse surface in a 701x468 window. Every press on the other 99% reached the next frame
that takes the mouse — `WorldMapFrame`, which pfUI's `modules/map.lua:45-47` makes a
`RegisterForDrag("LeftButton")` handle for the whole window. So dragging the map moved the
window, and whether it did depended on the zoom and where you grabbed; and a click never reached
`ProcessCanvasClickHandlers`, which is the only way a pin is ever dropped.

The container now takes the mouse and the wheel and drives the same controller. **The frame level
mattered as much as the mouse bit**: the hit sweep probes one `(strata, level)` plane in link
order and a parent is linked before its children (`0x764aa0`, `TargetFrame.lua:33` relies on it),
so the container tied with `WorldMapFrame` at level 1 still lost every press to its own parent.
It is re-seated to `map:GetFrameLevel() + 1` on every show, because the window is level 0 while
the canvas builds and level 1 once `ShowUIPanel` has raised it — a level computed once at build
time ties again the first time the map opens.

Measured after: a drag on the bare map area gives `WorldMapFrame` nothing, the container's
`OnMouseDown` once, and the scroll moves.

### `strtrim` was nil, and that ate every pin

With the click arriving, dropping a pin still stored nothing. `Map/Pins.lua:57` is
`text = strtrim(text)` and `strtrim` was deliberately absent — `script/stdlib.rs` lists it under
"NOT here" with the reasoning that an addon reaching for a later client's API should find what it
would find there: nothing. That reasoning is about the **1.12** surface and still holds there,
which is why the name is now in `compat/classic_api/string_trim.rs` instead: this build sets
`CLASSIC_API_VERSION`, and on the client these addons are written for the name exists. Both
spellings, because `AceConfigCmd-3.0.lua:31` binds `string.trim` while everything else calls the
global; the string metatable then gives `("x"):trim()` for free. Corpus call sites, bare ones
only: 5 in OpenMapClassic's AceConfigCmd, 2 in its own map files, 1 in
`pfUI/api/ui-widgets.lua:1472` on every keystroke of a search box.

Pins now store: `pins 0 → 1` on a driven click over land.

### The zoom's glide

`SCALE_RATE` was 10 — a 0.7 s half-life, still visibly moving two seconds after the last notch.
That was tolerable only while a notch could not accumulate, because the target was never more
than one rung away. Now that notches add up, the glide is the thing you feel, so the rate is 24
(a 0.29 s half-life). The pan's is untouched: a drag writes the scroll directly and never eases.

### The player arrow is on the wrong projection

`WorldMapUnit_Update` places `WorldMapPlayer` at `GetPlayerMapPosition("player")` as a fraction of
`WorldMapDetailFrame`, which the canvas pins to the canvas child. Both halves of that check out —
the arrow sits at exactly the fraction the game reports (measured: `arrowFrac 0.7351,0.6348` for
`GetPlayerMapPosition 0.7351,0.6348`), and the child **is** the host map's rect, confirmed against
OpenMap's own coordinates by mapping the view centre through `MapFromWorld` and landing on the
container's centre to the pixel.

What is wrong is which map that fraction is *of*. On a continent or the world, 1.12 measures
against Blizzard's `WorldMap\World` and `WorldMapContinent` art — an illustration, not OpenMap's
grid — so the arrow lands somewhere plausible and wrong; and over a zone the player is not in,
1.12 answers (0, 0) and hides it. `Addon_Ports/openmap_port`'s `Map/StockArrow.lua` places both
the anchor and the Model through OpenMap's own chain instead: the player's zone and his position
in it (`C_Map.GetPlayerMapPosition`, which takes a map id and does not care what the window has
selected) → `WorldFromMap` → `MapFromWorld`. The offsets are scaled by `child / self`, because a
`SetPoint` offset is in the **anchored** frame's units and the Model hangs off `WorldMapFrame`
while the child is scaled by the zoom — without that the error grows with the zoom, which is the
shape of "my arrow does not stay where it should on scroll". Every step is guarded, so a client
that cannot answer leaves 1.12's own placement alone. **Not verified offline**: a capture's player
has no zone (`GetBestMapForUnit` answers the continent), so this one needs a play test.

### "Show unexplored areas" had no art to show

Reveal mode draws the overlays the client has not reported as explored, out of `ns.MapReveal` —
a table scraped from the retail client, `"w:h:x:y"` → a list of **FileDataIDs**. Those ids name
retail files; this client resolves none of them (`SetTexture(1396762)` → nil), so every reveal
overlay asked for a texture that does not exist. Captured with the fog `default` and with
`reveal`, the same view came back **pixel-identical** — `compare -metric AE` says 0.

The overlays are not missing, only their names: `WorldMapOverlay.dbc` carries every one with its
texture and rect, and the explored half already draws from exactly that data through
`C_MapExplorationInfo.GetExploredMapTextures`. `BenillaMapTextures(uiMapID)` is the same list
without the explored filter (benilla-named, as `BenillaMapIDForSelection` is, so no addon mistakes
it for an API it can expect elsewhere), and `Map/RevealFromClient.lua` rebuilds `ns.MapReveal`
from it with paths in place of ids. One line of `Map/Stitch.lua` had to stop `tonumber`-ing every
entry. Measured: Dun Morogh has 20 overlays, 9 unexplored, and `ns.MapReveal[1426]` now carries
those 9 as `Interface\WorldMap\DunMorogh\…` paths where it used to carry retail ids. The render
is **not** verified — the stitch is built before a capture's setup chunk can run, and the addon's
own switch says `/reload required (overlays built on map open)`.

## Two map verbs disagreed about where the player was

> "even when I hit find me it says I'm not on the map, and where it shows the arrow is still
> incorrect" — grom

`UnitState::position` is the field three different compat verbs answer from: SuperWoW's
`UnitPosition`, UnitXP_SP3's `getUnitPosition`, and — through `player_on_continent` —
`C_Map.GetPlayerMapPosition`. It was fed from a streamed object's `Transform`, **read raw**, and a
`Transform` is Bevy's frame: `wow_to_bevy` is `(-y, z, -x)`. So the two map axes arrived swapped
and negated and the third was the player's *height*.

What that does depends on the size of the rect it is un-lerped against, which is why it looked
like two unrelated defects:

* against a **zone**'s rect — a few thousand yards — the height lands far outside `0..1` and
  `player_position_on` answers `None`. `C_Map.GetPlayerMapPosition(zone, "player")` → nil, which
  is OpenMapClassic's `UnitWorld` returning nothing, which is *"You aren't on the world map here
  (an instance or a place it doesn't cover)."* It is also `Map/StockArrow.lua` declining to place
  anything, leaving 1.12's own placement — the wrong one — standing. Both reports, one cause.
* against a **continent**'s rect — sixteen thousand yards — a height of a few hundred yards is
  comfortably inside `0..1`, so it answers a perfectly plausible wrong fraction.

1.12's own `GetPlayerMapPosition` was never affected: it comes off the per-frame world-map feed
(`ui_world_map.rs`, `bevy_to_wow` at the top), not off any unit record. So the client was in a
state no real client can be in — the 1.12 verb placing the arrow and the modern verb saying the
player was on no map at all. `minimap::blips::party_member_pos` had the conversion all along,
three feet away.

Fixed at the source, `ui_unit.rs`'s `wow_position`, so every reader gets world yards — which is
also what the real DLLs answer, so `UnitPosition` stopped being wrong for every addon that does
its own map arithmetic. Distance was the one read this never broke, the transform being rigid.

Measured in a `ui-worldmap` capture, the player parked at Northshire:

```
UnitPosition               = -8980, -160, 110          (was nil,nil,nil: see below)
1.12 GetPlayerMapPosition  = 0.4590921998024, 0.70085144042969
C_Map …(1415 Eastern Kingdoms) = 0.45909222960472, 0.70085144042969   ← agrees to 7 places
C_Map …(1429 Elwynn)       = 0.48847541213036, 0.4495050907135
C_Map …(1426 Dun Morogh)   = nil                       ← correct: he is not in it
```

and the arrow, centred on its own world point at 8x, lands on the container's centre:
`arrow 92.61986541748 * 6.323 = 585.64` against `container 585.66674804688` — a third of a pixel.

**The capture could not have shown any of this.** Its synthetic player
(`ui_script::demo_unit_feed`, the server-less UI fixture) carried no position at all, so every
`UnitState::position` reader answered nil there and the disagreement was invisible. It now reads
`Res<Player>` and publishes the capture's own parking spot in world yards; that costs one
ambiguous pair against `camera_saved::load_camera_pose`, written up at `UPDATE_ACTIONABLE_CEILING`.

## A 1.12 zone's base art is blank parchment, so only the cities drew

> "it will only paint the actual map art for cities it seems, everything else outside of coldridge
> valley, which I've discovered, is empty, I want to be able to see all of it" — grom

Two shots of the same view (Dun Morogh at 6x, `WOW_CAPTURE_EXPLORED=none`) settle what this is:
with the fog `default` the map is empty paper carrying nothing but zone names, coastlines and —
in the middle of it — Ironforge, fully painted. With `reveal` the whole continent is there.

That is not a defect in the art pipeline, it is what the data says. A 1.12 **zone** sheet
(`Interface\WorldMap\DunMorogh\DunMorogh1..12`) is parchment with the outline on it; every scrap
of painted terrain is a `WorldMapOverlay` piece, and the client hands out only the explored ones.
A **city** sheet has no overlays at all — `C_MapExplorationInfo.GetExploredMapTextures(1455)` is
empty and `BenillaMapTextures(1455)` is empty too — so the whole city is in the base art and draws
whatever the player has seen. Hence "only the cities", exactly.

So the port's `unexploredMode` default moves to `"reveal"`, with the one-shot migration this
addon already uses for the kind (`revealMigratedBenilla`, beside `tileModeMigratedBenilla`): a
save written before the default moved still pins `"default"`, and grom's does. Map fog in the
menu, or `/omc unexplored default`, puts Blizzard's fog back.

The "Darken unexplored areas" look is now load-bearing where it used to be nearly inert, and it
has a defect of its own worth writing down before someone rediscovers it: in `dim`, two of Dun
Morogh's and the Badlands' dungeon-entrance insets draw as solid black rectangles. In `show` the
same pieces are the small painted insets they should be. Not chased.

## pfQuest's pins were sized for one zoom, because nothing told it the zoom had moved

> "can only see the pfui pins at certain distances" — grom

A 1.12 map addon anchors its icons to `WorldMapDetailFrame`/`WorldMapButton` and keeps them a
constant size on screen by counter-scaling them whenever the map's scale moves. On 1.12 the only
thing that can move it is `SetScale` on one of those frames (Magnify, Mapster,
`WorldMapFrame_Minimize`), so that is what the addon hooks — pfQuest hooks all three of
`WorldMapFrame`, `WorldMapDetailFrame` and `WorldMapButton` (`pfQuest/map.lua:1622-1630`) and
recomputes from `WorldMapButton:GetEffectiveScale()` *inside* the hook, which is the right
arithmetic.

The canvas zooms by scaling its **child**. The effective scale pfQuest would read is therefore
correct, and the hook that would make it read it never fires. Measured over a glide from 8x to
30x with the counters armed at a capture's setup chunk:

```
before   pokes detail=0  button=0  pfMap.ResizeNodes=0    16 px icon → 25.3 px at 2x, 53.1 px at 30x
after    pokes detail=24 button=24 pfMap.ResizeNodes=24   (one per easing frame)
```

`MapCanvasMixin:OnCanvasScaleChanged` now announces the same news to 1.12 the only way 1.12 can
hear it: `SetScale` with each frame's *own* scale. It is a notification and nothing else — the
value is unchanged, so nothing moves, nothing is scaled twice, and an addon that ignores
`SetScale` is exactly as it was. `a_canvas_zoom_tells_the_1_12_frames_their_scale_moved` asserts
both halves, the calls and the unchanged value.

## `CLASSIC_API_VERSION` now says 1.18.0

At grom's ask: *"also need classic api to report version 1.18 in our client please"*. What sits
beside the real client is older — `ClassicAPI.dll`'s PE version resource reads `FileVersion
1.15.0.0` — and the highest number any addon in his folder tests is pfUI's
`PFUI_CLASSIC_API_LATEST = 11400`, the threshold for its "an update is available" chat line, not a
gate. So nothing measured needs 11800; it is what the player asked the client to say, and the
trade is the one that constant's own comment has always named: an addon that gates on a version
rather than on a function takes the newer branch and may reach for a name this layer has not
built, where it gets a clean `nil`-call error naming the function. The floor is unchanged and
still load-bearing — below `11304`, pfUI does not load at all.

## The player arrow was flashing because two things were placing it

> "my player arrow is still all messed up, its like flashing between a position and where I
> actually am" — grom

1.12 places the world map's arrow from `WorldMapButton_OnUpdate`, **every frame the map is
shown** (`WorldMapFrame.lua`, the `-- Position player` block): `PositionWorldMapArrowFrame`
against `WorldMapDetailFrame` when `GetPlayerMapPosition("player")` answers, and
`ShowWorldMapArrowFrame(nil)` — a hide — when it answers `(0, 0)`, which is every frame the
window is not on the player's own zone.

On a stitched map that placement is wrong in both arms: the fraction is measured against
Blizzard's own continent art, which is a different projection from OpenMap's grid, and the
`(0, 0)` arm fires constantly because the map underneath is usually some other zone. The port's
`Map/StockArrow.lua` already placed the arrow properly — on a `0.05 s` throttle. At 60 fps that
does not *replace* 1.12's placement, it **alternates** with it. Counted over 199 frames of a
capture, sampling the arrow model every frame:

```
before   shown 66, hidden 133   run: h h S h h S h h S h h S h h   (stock hid it on 199 frames)
after    shown 199, hidden 0    run: S S S S S S S S S S S S S S
```

That is the flashing, measured. It only started when `C_Map.GetPlayerMapPosition` began answering
at all — before the unit feed stopped publishing Bevy's frame as world yards, `WorldMap.lua`'s
`S.SetPlayer` path drew OpenMap's own arrow and the stock one stayed hidden, so there was nothing
to fight.

The fix is not to write after 1.12 but to stop it writing. `StockArrow.lua` wraps
`WorldMapButton_OnUpdate`'s global — the XML calls it by name, so replacing the global is enough —
computes the placement first, and for the frames where it has an answer makes
`PositionWorldMapArrowFrame` and `ShowWorldMapArrowFrame` no-ops for the length of the stock
call. Re-asserted on the map's `OnShow`, because three addons in this realm's own folder
(`FlightMap`, `LevelRange-Turtle`) replace that global outright rather than hooking it.

### Correcting *after* 1.12 would have cost a full UI pass every frame

The first version of this did run after the stock handler and re-show the arrow. It looked right
and was expensive, which is worth writing down because the same shape will come up again: a frame
going hidden → shown takes a **new link-stamp** (`WidgetArena::resequence_to_tail`, bits 21..38
of the packed `ZKey`), the stamp is in the extracted entry, and the extract gate compares
extracted entries. So an arrow hidden and shown once a frame moved one entry's sort key once a
frame, and `ui_script`'s gate — which otherwise skips the whole conversion when nothing changed —
missed on every single frame.

```
WOW_UI_GATE=1, stitched map, settled
  correcting after   [ui-gate] miss: entry 1292/1372 … ModelPane … z 6922020567064772608 → …066869760   every frame
  suppressing        [ui-gate] miss: capture mode (the gate never skips under a capture)   i.e. nothing differed
```

With his own saved variables and the map open that conversion is **1.19–1.54 ms a frame** on top
of a 0.88 ms extract (`WOW_UI_PHASES`, 5,148 quads at 1100x800). The map's whole UI pass is
2.1–3.0 ms/f against 0.6 ms with the map closed, and the frame itself 8.67 ms open against 3.73
closed — so the stitched map is the most expensive window in the interface and a gate miss on it
is not a rounding error.

The *point* is still written every frame, and the distinction is worth keeping straight: a
`SetPoint` is read by the extract once, after every handler has run, so the last writer wins and
the rect it sees is constant. A `Show` is not — it moves the frame in the draw order and the new
stamp is what the gate reads. Memoizing the point to skip the write looked like the same saving
and was a bug: 1.12 re-anchors `WorldMapPlayer` from its own handler and only the arrow frames'
two verbs are suppressed, so the frames where the value had not changed kept 1.12's answer on the
button that carries the arrow's tooltip.

## The arrow's heading froze wherever the player was not

`UpdateWorldMapArrowFrames` (`0x4a8d10`, `0x4a7c20`) copies the camera-tracked object's facing to
both arrows and leaves them alone when there is no such object. Ours tested "is there a player"
with `WorldMapState::player_uv.is_some()` — and that field is `GetPlayerMapPosition` on the
**displayed** map, which is a different question. A view sitting on a continent, on another zone,
or on an addon's stitched world answers `None` on every frame, so the arrow kept whatever heading
it had when the window last sat on the player's own zone: the right place, pointing the wrong way.

`player_facing_seen` is the real test, set the first time the feed pushes a facing — the feed runs
only where there is a player, and the facing it pushes is `player.facing()` unconditionally. Two
tests hold both halves: the heading follows off the displayed map, and before any feed (login and
loading screens) the arrow is left alone.

## pfQuest's pins were behind the map, and only ever for one zone

> "pfui pins are still messed up, can't see them at most zooms and the ones I can see them at are
> pretty useless" — grom

Two separate defects with one symptom, and the zoom-announcement fix of the previous round was
neither of them. With four nodes seeded into Dun Morogh and the rest from pfQuest's own database:

```
zoom 4 (host = continent)   pfQuest pins built 131, shown 0      ← GetCurrentMapZone() is 0
zoom 8 / 16 / 30 (zone)     built 131, shown 131, 13.6 / 15.2 / 17.9 screen px
```

The sizes were right all along. What was wrong was the **set** and the **level**.

*The set.* `pfMap:UpdateNodes` opens `local map = pfMap:GetMapID(GetCurrentMapContinent(),
GetCurrentMapZone())` and returns at once when that is nil. On Blizzard's map that is the whole
story, because the window only ever shows one map. On a stitched map the view is usually looking
at several zones and only the map underneath has any pins at all — and zoomed out far enough that
OpenMap switches the map underneath to a continent, `GetCurrentMapZone()` is 0 and **every pin
disappears**.

*The level.* pfQuest fixes no frame level: every pin is a child of `WorldMapButton` and takes its
level, 3. `S.Build` lays 80 levels of stitched art over the canvas, `artTop` 188. So at zoom 8,
131 pins answered `IsShown()` and **not one pixel of any of them was on the screenshot**. Questie's
and Leatrix's are lifted for exactly this reason (`Map/Extras.lua`); pfQuest reached nobody's list
because it does not place its pins through HereBeDragons.

`Map/PfQuest.lua` (new, port-authored) does both: it lifts pfQuest's own pins above `S.artTop`,
and for every zone in view that is *not* the map underneath it places the **quest log's** nodes
(`pfMap.nodes["PFQUEST"]`, what `quest.lua` writes) through pfQuest's own `BuildNode` /
`UpdateNode` / `ResizeNode`, so they are its pins in every way a player can tell — its textures,
its `WorldMapTooltip` tooltips, its zoom sizing. Quest-log nodes only, not the database search's:
a search can put thousands of spawns on one zone and twenty zones of that is a different
complaint. Bounded at 300 pins, refreshed on `OpenMap_ViewChanged` (throttled to a few a second)
and on pfQuest's own `UpdateNodes`. A switch in the map's own checklist, shown only when pfQuest
is loaded, as Questie's row is.

Measured after, same seeds: continent zoom 12 bridge pins shown where 0 pins showed before; zone
zoom 131 of pfQuest's own now visible plus 5 neighbours'.

## Zone sheets butted against each other, so the continent looked like a grid of boxes

> "it looks super boxy and weird, edges of maps are the same, is there a way that we can blend
> together maps that overlap?" — grom

`Media/Textures/MapZoneDilate/<uiMapID>.tga` is one 256x256 alpha mask per Classic outdoor zone,
Voronoi-dilated so the forty of them tile each continent with no gap. They are **binary**:
measured over four of them, 19k–48k pixels at alpha 0, 12k–51k at 255, and under 250 pixels
anywhere in between. Every sheet, and every shade over an unexplored one, therefore ends on a
crisp line against a neighbour painted at a different brightness, and the two sheets are different
paintings of the same ground. Nothing blends because nothing was asked to.

`scripts/soften-zone-masks.py` writes `MapZoneSoft` beside it: the same coverage dilated 2 px,
blurred 3 px, and multiplied by a rect ramp that reaches zero 5% in from the sheet's own border.
The inset is the half that is not obvious — a 1.12 zone sheet paints its own torn parchment frame
and its own sea right to the edge of its rect, and the shipped masks are cut so that none of that
shows. Softening with no inset pulls it back in: measured, a hard straight line of Wetlands'
parchment border across a view where the binary mask had a soft coast. With the inset, the land
the mask gives up is covered by the neighbour's own dilated mask, which is what the dilation was
for.

Captured at the same view before and after, the vertical and horizontal seams across Khaz Modan
and the Wetlands are gone and the continent reads as one painting; at zone zoom (22x over
Ironforge) the hard diagonal where the next sheet cut in is gone too. `MapZoneDilate` stays beside
it as the script's source, so the transform is re-runnable and the two can be compared.

### Where "darken unexplored areas" did not reach

The shade over a zone the player has not found takes `ZoneMask(...)`, which answers only for the
forty zones in `S.ZoneMaskIDs`; the zone's **art** falls back to the plain edge feather when there
is no mask (`PlaceBase`). So a zone with no generated mask was drawn and never shaded — the art
had a fallback and the shade did not. Both shade paths now take the same fallback the art takes.
On this realm that reaches Hyjal (2482) and anything added later; the realm's other new land
(Alah'Thalas, the Grim Reaches, Dun Kithas, Ambershire) is painted *inside* the vanilla sheets
rather than given maps of its own — measured off the client, 47 zone maps in all, 1411–1458 plus
2482, and no others.

## Cities: a half-faded plan over the zone's own painting, and the minimap you cannot have

> "on certain cities I can't get it to go into the minimap view, or it does but there is still an
> overlap of the map art above it" — grom

Two different things, one of them not a defect.

*The overlap.* A city's own sheet crossfades in over the zone's painting of the same ground across
`CITY_FADE`, a share of the view. Halfway through that band the city is a half-opaque sheet over
the zone's art, and a 1.12 sheet is parchment with no transparent surround, so it reads as a dark
rectangle sitting on the map. Measured over Ironforge: a grey box at zoom 30, the finished plan at
70. The band is now `{ 0.26, 0.36 }` rather than `{ 0.2, 0.4 }` and the three cities with no
traced outline (Stormwind, Ironforge, Darnassus) are drawn through `FEATHER_WIDE` rather than
`FEATHER` — 16% of the sheet rather than 9%. Neither removes the blend; they shorten the zoom
range that shows it and soften the box, which is the half a player can see.

*The minimap.* Over a surface city `Close.lua` capped the minimap at `CITY_MINI` (0.5, and 0.15
over Orgrimmar and Thunder Bluff), on the reasoning that a city's own plan should lead. That is a
taste, so it is now a setting — "Minimap detail in cities", default 100%, dialling down to
upstream's own caps.

Ironforge and Undercity are a different case and the answer there is no. `Close.lua` keeps the
minimap off them because the minimap at those coordinates is the *surface* — the mountain, the
ruins — not the city. That is true of this install and not only of retail: `textures\Minimap` on
the player's own chain holds `Azeroth` and `Kalimdor` and a folder per dungeon, and no folder for
any city (measured across 112,411 files). There is no interior minimap to show, so the two
underground cities keep their plan whatever the new setting says.

## "Darken unexplored areas" drew a grid of grey boxes, because the mask it used is dilated on purpose

> "it would be really nice if the darkened areas were not just massive squares on the map, and
> should fit into the actual edges of the terrian if that makes sense, also I shouldn't see this
> dark squares on the fully zoomed out world map"

Two separate faults with one symptom, and the second one is the kind that is only obvious once you
stop looking at the code and look at the picture.

### The shade had two paths and the cheap one was a rectangle

`Stitch.lua`'s `Shade` darkened a zone two ways. A zone the player had been to got **one darkened
copy of each unexplored piece's art**, which carries that piece's own alpha and therefore the shape
of the ground. A zone the player had found *none* of got `Shade.Texture`: a single
`SetColorTexture` over the whole 1002×668 art rectangle, cut down by the zone's land mask.

The land masks are `MapZoneDilate` — forty hand-made files whose own purpose, stated in their
generator, is to be **Voronoi-dilated "so that the forty of them tile each continent with no
gap"**. For a zone that is not on a coast, a mask that tiles the continent *is* the zone's
rectangle. So the cheap path painted a grey box, by construction, for every inland zone.

Measured at zoom 2.5 over the Eastern Kingdoms with nothing explored: a grid of flat grey
rectangles with two or three coastal zones the only honest shapes among them.

### …and the expensive path was covering something this fork does not have

The flat path is **gone**, and so is the copy layer behind it. The copies exist upstream for a
stated reason: they are drawn over the **baked tiles** (`ns.MapZoneArt`, one pre-rendered texture
per world tile standing in for the live layers at mid zoom), and a baked tile is many pieces in
one, so it cannot be tinted piece by piece. This fork has no baked tiles — `Data/ZoneArt.lua` is
three lines, *"Forever MapZones bake removed. Baked path disabled."*, and its `colorMatch = -1`
means `Baked.use` can never become true. The copies were covering nothing.

So the darkening is now one line in `GradeEntry`: multiply an unexplored piece's **own** texture by
`Shade.DIM`. That is the same picture — a texture multiplied by `DIM` is a texture multiplied by
`DIM`, whether it is the art or a copy of the art over it — and it is a *better* one in a way the
copies had to work for: a zone's base art carries no piece (`PlaceBase` passes `false`) and the
overlays only ever cover land, so the sea a 1.12 sheet paints stays bright by construction, where
the copies needed a land mask to achieve the same thing.

That removed `Shade.Texture`, `Shade.Zone`, `Shade.Pieces`, `Shade.Colour`, `Shade.Near`,
`Shade.Show`, the per-zone shade cull and the `Shade.root` layer — about 120 lines down to four
lines of state and one function. `shadeRoot` is kept, empty, only so every layer above it keeps the
frame level it had.

Quads a frame at zoom 5 with half the overlays explored: `show` 4,729 · `dim` **4,675** · `hide`
4,550. Darkening a map now costs *fewer* quads than not darkening it, because the colour-match twin
over a darkened piece is hidden rather than drawn. Before the change `dim` was 5,124 against
`show`'s 4,674 — 450 extra quads, every one of them masked.

Frame times, measured once the machine was actually idle — which is the point worth keeping:
`show` **5.20 ms** · `dim` **5.14** · `hide` **4.88** (240 frames each, same scene, zoom 5).
Darkening is free now. Every earlier reading that night shared the machine with a release build and
was worthless: the same `dim` scene read 8.68 ms, then 8.94, then **26.05** under load average 8.
Quad counts were load-independent and said the same thing throughout, which is why they are the
numbers above. A frame-time A/B taken while something else is compiling is not a measurement.

*What is given up, stated plainly.* The flat shade sat on `shadeRoot`, **over** the close-up
minimap terrain; the piece copies sat under it, and the tint is the art itself, so neither darkens
the minimap. At a high zoom inside a zone you have explored none of, the minimap terrain therefore
reads at full brightness with the darkened sheet showing around it. That was already true of
upstream's behaviour for any zone you had partly explored — the flat path only ever ran for
"none of it" — and buying it back means a rectangle, which is the thing this whole section is
about. Left as it is, deliberately.

### A fog that was the only thing on the whole-world view

The darkening was drawn at full strength "from every zoom". At the whole-world view the *zones' own
art is not drawn at all* — `DETAIL_FADE` starts at zoom 3 — so on the world map there was Blizzard's
clean painted world with nothing on it but the fog's rectangles.

It now rides `detailNow`, the very ramp the art it darkens rides. Measured on the current build:
the whole-world view with "Darken unexplored areas" **on** and with it **off** differ by **0
pixels**. The same comparison before the change differed by 84,818.

Riding the art's own ramp is also what bounds the cost. `Shade.vis` is false out there, and while
it is false nothing is *built*: at the far zoom the cull box is a whole continent, so the old code
was free to lay out the piece copies for forty zones at once.

### The cities had to be switched off, not faded

A city's own sheet is darkened by **multiplying its art** (`cities.Dim`), not by a shade laid over
it, so it cannot be faded out with everything else — a vertex colour has no alpha to ramp. Left
alone, an unvisited city stayed a small hard black rectangle on the world view after the rest of
the fog had gone. It now reads `Shade.vis` too, and `S.SetShadeZoom` re-runs `cities.Dim()` when
that crosses. That is also the `black-rectangle dungeon insets in Darken mode` from an earlier
report: half of the remaining pixels at the world view were cities, and the count went 2,894 → 1,385
→ 0 as the two were fixed.

## A land mask for every map, generated from the exploration overlays

The hand-made mask set has **40** files. This realm's `WorldMapArea.dbc` has **175 rows**. Every
map with no mask was drawn through a plain edge feather — `MapFeather` is opaque from 7.8% in, so
over a zone-sized sheet that is a rectangle with a thin soft rim — and shaded the same way.

`cargo run -p benilla-app --example bake_zone_land` writes a mask per map from the client's own
data: the union of that map's `WorldMapOverlay` alpha, composited into the 1002×668 sheet at each
overlay's `offsetX/offsetY` and downscaled to 256×256. The overlays are the pieces the game reveals
as you explore, cut to the shape of the ground, so their union is the map's land and nothing else —
which is exactly what "should fit into the actual edges of the terrain" asks for, and it comes from
the player's own install rather than from a table somebody traced.

**53 maps have overlays**: the 40 stock outdoor zones, Alterac Valley, Hyjal, and 11 of the realm's
own — Gillijim's Isle, Lapidis Isle, Icepoint Rock, Tel'Abim, Gilneas, Thalassian Highlands,
Blackstone Island, Balor, Northwind, Grim Reaches, Moonwhisper Coast. `scripts/overlay-land-index.py`
turns the baked folder into `Data/OverlayLand.lua`, because Lua cannot ask whether a texture file
exists — and a mask whose art is missing is *dropped* by the engine, so the whole rectangle draws,
which is the very defect this set removes.

Two things the baker had to get right, both recorded in its own source: the reveal is alpha-over
rather than `max`, because `WorldMapFrame.lua` puts one texture per piece on the detail frame at
the default blend; and bare pixels the overlay art completely *encloses* are flood-filled, because
the pieces are feathered into their own rects and where two abut their ramps cross below opaque —
Westfall's raw union had 10,165 pinholes through the middle of the zone.

Where the two sets disagree they disagree in the expected direction. Against the hand-made masks,
84–93% of the generated coverage falls inside theirs, while only 50–76% of theirs falls inside the
generated — that gap *is* the dilation, filling sea to tile the continent. So the two are used for
different jobs: a zone's **sheet** still prefers the dilated mask, because a sheet has to reach its
neighbour; the **shade** prefers the generated one, because a shade should stop at the coast.

**76 maps have no `WorldMapOverlay` rows at all** — the six cities, two battlegrounds, every
instance, and about twenty of the realm's own outdoor pockets, Alah'Thalas among them. No source in
the client can give those a coastline, so they keep the feather fallback, now `FEATHER_WIDE` (13.7%)
rather than `FEATHER` (7.8%): a sheet laid down rather than a box cut out. That is the half of
"edges of maps are the same" that can be answered without new art.

## Zone sheets were painting parchment on the open sea

The same dilation, one layer up. A zone's **sheet** is cut by `MapZoneSoft`, and that mask is
dilated so the forty of them tile a continent with no gap — which is right on land, where the
dilation is what closes the seam to the neighbour, and wrong past the coast, where there is no
neighbour and nothing underneath. So a zone painted its blank parchment on the ocean. Measured at
zoom 6 west of the Eastern Kingdoms: pale rectangles floating in the Great Sea at world
(0.725, 0.483) and (0.748, 0.407), both inside the rects of stock zones that *have* a mask.

`scripts/clip-zone-masks-to-coast.py` writes `MapZoneCoast`: `MapZoneSoft` intersected with the
continent's own land — the union of every `MapOverlayLand` mask — **morphologically closed by 500
yards**, then grown by a **300-yard coastal margin** with a 150-yard feather.

Three numbers, each measured rather than chosen:

- **500 yards** because the close has to fill the gaps *between* zones without filling the ocean,
  and a close by R removes exactly the background a disk of radius R cannot sit in — so R must
  exceed the widest enclosed gap's **inradius**, not its width. Those are 466 yards on Kalimdor
  and 267 on the Eastern Kingdoms; after the close, zero enclosed gap pixels remain on either.
- **300 yards** because a 1.12 sheet deliberately paints the hatched shallows off its own coast
  and those should stay. 10.4% of everything the forty sheets paint sits more than 600 yards past
  any land; at a 600-yard margin a straight rect edge is still plainly visible off the Wetlands,
  at 300 the kept water follows the coastline everywhere.
- The buffer is sized in **yards, not world units**, because the sheet is 44,533 yards across a
  world-u and 29,689 across a world-v — exactly 1.5:1, the detail frame's 1002:668. A circular
  dilate in world units would have been an ellipse on the map.

Twelve genuinely landlocked stock zones lose **0.0%** — that is the guard the script refuses to
ship without. Darkshore loses 53%, Teldrassil 46%, Stranglethorn 39%, Durotar 27%; all of it is
water.

## The map could be dragged out of its own window

> "make it so the world map can't move out of the frame like it is now, still pan and zoom when
> zoomed, but zoomed out should fit and stay in the frame"

`WorldMap.lua`'s `Extents` gives the view `EDGE_SLACK = 0.2` of room past the world's edge, so the
wheel can zoom about a point near the edge without the pan fighting it. The slack is a fifth of a
**world** width, and it does not shrink with the zoom: at zoom 30 the view is a thirtieth of the
world, so a fifth of a world is six screenfuls of empty sea. Measured before the change — the view
driven to the world's top-left corner at zoom 6 sat there, and the whole window was open water with
a strip of the world's top edge along the bottom.

`mod.db.clampView`, on by default, drops the slack to zero and makes `Range` return the centre
outright on whichever axis the world is smaller than the view, at every zoom rather than
interpolating out of it — that second half is what "zoomed out should fit and stay in the frame"
asks for, because interpolating let the world slide about inside its own letterbox. Driving the
view at the world's corner now answers:

```
zoom  1   →  u 0.5000  v 0.5000     (locked centred: the world fits)
zoom  2   →  u 0.2500  v 0.2555     (half a view from the edge)
zoom  6   →  u 0.0833  v 0.0852
zoom 20   →  u 0.0250  v 0.0255
```

i.e. the map's edge meets the window's edge and stops, at every zoom. The cost is that the wheel can
no longer zoom exactly about a point hard against the map's edge, which is what upstream bought with
the slack; "Keep the map in the window" in the options turns it back off.

## The `World.zmp` warning was the data agreeing with itself

Every boot logged `world map: no zone bitmap for World: reading Interface\WorldMap\World.zmp: file
not in patch chain`. The realm's `WorldMapArea.dbc` carries three `areaID == 0` rows — `13 Kalimdor`
(map 1), `14 Azeroth` (map 0) and `694 World` (map 0, **all-zero rect**) — and the reference's own
catalog walk selects continents by exactly that column, so the third reaches our catalog too.

It has no rectangle, so there is nothing to hover; and the reference ships no bitmap for it either —
`Interface\WorldMap\` holds exactly `Azeroth.zmp`, `Kalimdor.zmp` and `Expansion01.zmp` across the
whole 112,523-file chain. Nothing a player sees carries the row: `uimap::build_graph` drops it by
art folder and the realm's own `Overrides.lua` pins `CONTINENTS_LENGTH = 2`. So the miss is now a
`debug!` line with the reasoning in it, and the `warn!` is kept for a continent that *does* have a
rectangle and *is* missing its bitmap — which is the case worth seeing.

## A 12 px FontString inside a zoomed canvas emptied the glyph sheet 27 times in four minutes

His session logged `ui_text: glyph sheet full (…/4194304 texels, N cells) — resetting at the frame
boundary` **27 times in four minutes**, N running from 460 to 2,537. Every one of those drops the
whole glyph cache and the next frame re-rasterizes every string on screen. That is a hitch, 27
times, and it is a large part of "we need the whole thing running smoother".

**The producer is `AtlasCFMWorldMapCursorText`** — Atlas-CFM's world-map cursor coordinate
readout, a Friz Quadrata **12 px** FontString created directly on `WorldMapDetailFrame`
(`CFMAtlas/AtlasUI.lua:561`) and rewritten from an `OnUpdate` on that same frame every frame the
cursor is over the map. It is on in his saved variables (`AtlasCursorCoords = true`).

Nothing about that is wrong. `MapCanvas.lua` reparents the detail frame into the canvas and the
canvas zooms by **scaling that child**, so the FontString's effective scale is the zoom: 12 px ×
his 1.6875 seam × a canvas scale of 6.9 is **140 device px per digit**, and the string is different
every frame, so a glide minted a fresh set of ~13 display-size cells per frame. The evidence is the
correlation: every one of the 27 resets opens within ~2 s of a `world map art: … scale N` line with
N > 1, and there is not one while the canvas sits at its resting 0.90.

**The engine was what turned it into a hitch**, so that is where it is fixed. `raster_ppem()` now
rasterizes at exactly the requested size up to **64 device px** and snaps to a third-octave ladder
(`64, 81, 102, 128, 161, 203, 256`) above it, with `cell()` scaling the cached cell's extent and
bearings by `ppem / rung` so the quad lands on the same device pixels. **Metrics are untouched** —
`chars` stays keyed by the true ppem, so every advance, wrap and `GetStringWidth` is bit-for-bit
what it was. 192 device sizes over one glide become 7 rasters. 64 is chosen so nothing the stock
interface draws at 1:1 is quantized: the largest is `ZoneTextFont`/`WorldMapTextFont` at 32 units
after the reference's own cap, 54 device px on his screen.

Same reproduction both sides — his saved variables, all his addons, 1,200 frames, the canvas glided
between min and max zoom every 90:

| | `glyph sheet full` | cells rasterized | sheet occupancy |
|---|---|---|---|
| before | 3 | 6,623 | sawtooth 0 → 95% → reset |
| after | **0** | **1,424** | climbs once to 30.2% and stops |

Saturation is the real result: the cache reaches a bounded steady state instead of sawtoothing.

Two things came with it. A sheet reset no longer clears the **metric** cache — `chars` holds pen
metrics and shaper keys and nothing about the sheet, so clearing it made the frame after a reset
re-*shape* every string as well as re-rasterize it, which is the expensive half. And a new
`note_loud_cell` line names the offender once per `(face, rung, radius)`, with the string that
asked for it:

```
ui_text: a 128 px cell for '7' in 'Fonts\FRIZQT__.TTF' (outline radius 0) is 65×91 texels,
1/709 of the glyph sheet, drawn at 115 px — asked for by "70.1, 11.5" (byte 0).
```

`"70.1, 11.5"` is Atlas-CFM's readout and nothing else — two lines for a 1,200-frame run. The next
session that does this will say so itself instead of needing to be correlated out of timestamps.

Quality was checked rather than assumed: four THICKOUTLINE rows at the ladder's worst points
(0.889× minify, 1.118× magnify), same scene, both binaries. A control band with no rig text is
**pixel-identical**, the tight bounding boxes of the 72 px and 90 px rows are identical to the
pixel, and the text bands differ by 4.6–6.0% RMSE — edge antialiasing, invisible at 1:1.

## The stitched map never said which zone you were looking at

Blizzard's map writes the zone's name in the window chrome, because the window only ever shows one
map. The stitched map is a continuous canvas with no "current map" to name, and measured over a
capture sweep at zoom 1, 2, 3, 4, 5, 6, 10, 20 and 40, the only lettering on screen is what the art
itself paints: the world sheet's `KALIMDOR` / `EASTERN KINGDOMS`, off the window's edge by zoom 3;
each continent sheet's painting of **its own** name (this client's continent art paints no zone
names at all — 1.12's `WorldMapContinent` sheets are coloured zone blobs and a title); and each
zone sheet's sub-area names, `MENETHIL HARBOR`, `DUN ALGAZ`, which name a place inside a zone and
never the zone. **From about zoom 3.5 to about zoom 10 there is no zone name anywhere on screen**,
and that is the whole band a player pans around in.

Upstream fills this with `ns.MapLabels` and `Stitch.lua`'s `Letter()`; neither is usable here.
`Data/Labels.lua` is empty in this fork because the positions were hand-placed against hand-cleaned
art this client does not have, and `Letter()` builds one FontString per glyph plus an eight-tap
halo ring per glyph — its own comment admits every one is moved on each frame of a pan and redrawn
on each frame of a zoom, which is the glyph-sheet defect two sections up, by construction.

`Map/ZoneNames.lua` is one plain outlined FontString per zone instead. Three things make it cheap:

- **It hangs off the view, not the canvas.** The holder sits on `WorldMapFrame.ScrollContainer`,
  whose effective scale measured **1.0000 at every zoom** while the canvas measured 3.5261 at zoom
  5. A font height in view units is therefore a fixed device ppem, and `(face, glyph, ppem,
  outline)` keys one cell set for the whole session. Measured: **size 14 at every zoom in the
  sweep**, and zero `glyph sheet full` lines. It is the same move `MapCanvas.lua` already makes
  with `WorldMapFrameAreaFrame`.
- **Positions still ride the canvas**, anchored to `WorldMapButton` with the `button / holder`
  scale factor `Map/StockArrow.lua` documents, so a pan is carried by the layout for free and only
  a zoom needs the callback.
- **Two zoom bands, both read off the sweep.** In at `{ 3.4, 5.0 }`, a little ahead of
  `MUTE_FADE = { 4, 7 }` so the name is already there when the art stops helping; out at
  `{ 10, 16 }`, where the zone sheet's own lettering has taken over (`MENETHIL HARBOR` is fully
  readable at zoom 10 and mush at 5). A per-zone band in the style of `CITY_FADE` was tried and
  rejected: The Barrens fills the view at zoom 4.4, so its name would fade out before it finished
  fading in, and Moonglade fills it at 19.3 and would hang on past zoom 40.

The label is placed at the zone's rect centre **clamped into the part of that rect which is on
screen**, inset by half the measured string. Pinning to the raw centre has two failures a player
meets at ordinary zooms: a zone whose centre is off screen gets no name at all — between zoom 8 and
10 that can be the very zone being looked at — and a centre near the canvas edge gets the word
sliced, because the view clips its children. Measured at zoom 9 over Dun Morogh: **2 labels before
the clamp, 6 after**, none sliced.

Cities are excluded (that is `Stitch.lua`'s own `S.stats.cities`), the whole thing is one
`zoneNames` toggle, and with it off the shot is byte-identical to one taken with the file absent.
Honest remainders: a name can overlap the sheet's own lettering (`DUN MOROGH` over `KHARANOS` at
zoom 13, at 50% alpha), and during an easing zoom a label lags radially by a frame or two because
the view callback is throttled to 0.15 s — pans are exact.

### `securecallfunction`, and why an empty taint system still needs one

Wiring that file up took the corpus's "survived a UI probe" column from 86/87 to **85/87**, and the
failure was not in it: `OpenMapClassic/Libs/CallbackHandler-1.0/CallbackHandler-1.0.lua:19`,
`attempt to call upvalue 'securecallfunction' (a nil value)`. Ace3's modern `CallbackHandler`
upvalues that global on its line 10 and calls it for **every handler of every event**, so the first
callback any addon shipping a post-2022 Ace fires raises. It had simply never fired before — the
callbacks were dead for the other reason, two sections up.

1.12 has no taint, so there is nothing here to make secure. But the half of the contract that is
not about taint is the half library code leans on: it is a **protected** call, so one handler
raising does not stop the registry walking the rest. `securecallfunction`, `securecall` (which also
takes a global's name), `issecure` and `forceinsecure` now live beside `seterrorhandler` in
`stdlib.rs`, with failures going to `geterrorhandler()` exactly as the reference's own secure
dispatch does — so an addon bug still reaches the log rather than being swallowed. Back to 86/87.

## 2026-11-05: five defects from one play session, and what each turned out to be

### A saved-variables file full of `nil` is a file that deletes the addon it belongs to

grom: *"I'd also like to get advanced trade skill window2 working … I can't even get number 2 to
load right now."* His log had three runtime errors from it, all the same shape:

```
AdvancedTradeSkillWindow2.lua:844:  attempt to index global `ATSW_Profession' (a nil value)
AdvancedTradeSkillWindow2.lua:5931: attempt to index global `ATSW_Bags' (a nil value)
AdvancedTradeSkillWindow2.lua:5990: attempt to index global `ATSW_Bank' (a nil value)
```

All three are assigned `{}` **at file scope** — lines 294, 5929 and 5986 — and the chunk ran: the
loader logged all five files, and the traceback has `ATSW_OnEvent` (line 2504) calling
`ATSW_ShowTrainingPoints` (4269), both past the first of them. So the tables existed and were
taken away, and `benilla-config/saved/AdvancedTradeSkillWindow2.lua` says by what: **19 of its 24
declared names stood at `NAME = nil`.**

An addon's saved file is executed **after** its own Lua (`0x51f4b5`, "after the files set their
defaults"), which is what makes a `nil` line destructive rather than merely useless — in a fresh VM
a global is already nil, so the line carries nothing and can only delete. And once written it is
self-sustaining: the nil it forces is what the next shutdown reads back and writes again, so one
bad write is permanent. The reference does not write them, which is why no real `SavedVariables`
file has ever had a `= nil` line in it.

Two halves, because the first alone would still cost a session: the per-addon writer skips a nil
global (the **flat** `RegisterForSave` file still writes them — it is read *before* FrameXML, where
a nil line and an absent one mean the same thing), and the loader drops `NAME = nil` lines a
previous build already wrote, matched narrowly against that addon's own `## SavedVariables` set. It
is not one addon: his install carried poisoned files for **five** — ATSW2 (20 lines), BigWigs (4),
ImprovedErrorFrame (2), MasterTradeSkills (1), SuperCleveRoidMacros (1).

With it fixed, every one of ATSW2's 24 variables is a table at the first handler, and
`ATSW_ShowTrainingPoints()` — the function that raised fifteen times — returns.

### A pfUI skin that was skinned as far as line 63

`pfUI-addonskinner`'s skins run at `VARIABLES_LOADED`, and most of ATSW2 does not exist then:
`ATSW_CreateListButtons` builds the recipe rows, the tool buttons and the reagent buttons, and
`ATSW_Show` calls it behind an `InitializedOnShow` flag — so the first time `ATSWReagent1` exists
is the first time the player opens a profession. The skin's own line 64 is
`local size = btn:GetHeight()` over that button, `addonskinner:Skin` pcalls each skin, and so the
raise was swallowed and **everything below that line was never applied**: the scrollbars, both
dropdowns, the four popups, the Custom Sorting window — and the profession tabs, which are version
2's one addition over version 1 and the thing grom actually asked about.

The body is now a function behind `if not ATSWReagent1 then return end`, re-applied from a
`hooksecurefunc` on `ATSW_CreateListButtons`; the hook is installed *before* the first call,
because that call is inside the skinner's pcall and a raise there would take the registration with
it. The tabs get pfUI's own skill-line-tab treatment, the one the spellbook's column already uses
(`pfUI/skins/blizzard/spellbook.lua:42-59`): strip the vanilla `SpellBook-SkillLineTab` plate, skin
the button around its own normal texture (which is the profession's icon), inset the texcoords, and
stack the column at the border's gap. Re-run on `ATSW_SelectTab` and `ATSW_AttachTabsTo`, because
`ATSW_RefreshTabs` re-textures a tab on every refresh and the column is re-anchored when the window
changes page.

Measured before the first open: 8 tabs, 0 skinned. After: **8 of 8 skinned**, and
`ATSWReagent1`, `ATSWCSFrame`, `ATSWShoppingListFrame`, `ATSWConfigFrame`, `ATSWReagentsFrame`,
`ATSWSearchHelpFrame`, `ATSWBuyNecessaryFrame` and `ATSWRankFrame` all carry their backdrop.

### The player arrow was the one piece of the map left outside the canvas

grom: *"my player arrow goes to the wrong spot at any zoom level, this needs to be accurate all of
the time."*

`WorldMapFrame_OnLoad` builds the arrow with `CreateWorldMapArrowFrame(WorldMapFrame)`
(`WorldMapFrame.lua:19`), so its parent is the **window**, while `MapCanvas.lua` reparents
everything it is anchored against into the canvas. `SetPoint`'s offsets are in the positioned
frame's own units, so the offsets the stock update computes — `playerX * GetWidth()`, times
`WorldMapDetailFrame:GetScale()`, which `SeatOnCanvas` pins at 1 because the zoom lives one level
up on `ScrollContainer.Child` — are short by exactly the canvas zoom. Measured on a 1600x900
harness with the view centred on the player: exact at zoom 1, **250.5 x 501.0 screen px out at
zoom 2**.

`WorldMapPlayer` — the invisible mouseover rect for the same spot, set from the same two FrameXML
lines — has always been right, because 1.12's XML nests it under `WorldMapButton`, which **is** in
the canvas. That makes it the oracle the test uses rather than a recomputed expectation, and the
new test walks zoom 1, 1.5, 2.5 and 4 asserting the two agree within a pixel.

Not reparented like the detail frame and the button: the arrow is a size-less `Model` whose rect is
the arrow file's bounding box, so inside the canvas it would grow with the zoom, and there is no
frame scale that fixes the size without undoing the position — both read the same effective scale.
The cost of staying outside is clipping, hence an explicit bounds test, which is a hide the stock
code never needed because a map that cannot pan cannot put the player off-screen.

That test is arithmetic on the controller's own normalized scroll, and the art's size is read off
`WorldMapButton` rather than the detail frame, because **this runs every frame the map is open**:
the detail frame is `SetAllPoints` to the canvas so its width is derived, `GetLeft` on a dirty tree
measures 30-370 us against 0.42 us settled, and a pan writes the scroll every frame.

While in there: `InstantPanAndZoom` set `Child:SetScale(scale)` from its raw argument and
`GetCanvasScale` clamps to the zoom ladder, so a scale past the ladder's ceiling drew the art at
one scale while every extent, pan clamp and pin placement was computed for another. It clamps
first now.

### The map window fell out of its own stratum every time it opened

grom: *"the map needs to be on a higher level as I can see my unitframe over it."*

`WorldMapFrame.xml:5` declares `frameStrata="FULLSCREEN"`. Measured on his install: **FULLSCREEN
with no addons, MEDIUM at level 0 with his** — the bottom of the same bucket pfUI's unit frames
live in (`pfUI/api/unitframes.lua:413`). Five visible frames drew over the map rect, and every
MEDIUM frame tied with it.

No addon lowers it. A `WOW_WATCH_STRATA=<FrameName>` instrument (new, beside `SetFrameStrata` and
`SetParent`, printing the Lua caller) caught one `SetFrameStrata("FULLSCREEN")` from the loader and
then the real culprit: `WorldMapFrame:SetParent(UIParent)`, from
`WorldMapFrame_Minimize` (`WorldMapFrame.lua:183`) by way of `WorldMapFrame_OnEvent` — the realm's
own FrameXML, on the open path. A reparent forces the moved frame into its new parent's stratum
(`0x76ab5a`, pinned by `script::tests::setparent` off the binary), and `UIParent` is MEDIUM.

The reparent is right and stays; the window's own declared stratum is re-asserted instead, on
`SeatLevels` — which already re-seats the frame levels on every show for the same kind of reason —
plus hooks on `WorldMapFrame_Minimize`/`_Maximize`, since the minimize runs while the window is
already up. After: FULLSCREEN, and **0 visible frames over the map**.

### Fade the map while moving

grom: *"It would also be nice if the whole map window went to 80% transparentcy when the player is
moving."* `mapFadeWhileMoving` is the percent, 0 off, default 80, with a slider on the Options
window's Interface page; 1.12 has no such behaviour, because 1.12's map cannot be read while
walking either way.

Written as a **factor** of whatever alpha the window already has, not as an absolute, because that
alpha belongs to somebody else: pfUI sets it from its own saved config and offers shift-wheel over
the map to change it (`pfUI/modules/map.lua:67`). The base is re-read whenever the live alpha is
not the one this last wrote, which is the signature of another writer — so their setting is what
gets faded rather than what gets overwritten, and closing the map restores it.

`GetUnitSpeed("player")` is the movement test: 1.12 has no "is the player moving" verb, and that
one is ours, always present, and 0 standing still by construction — the same move flags the engine answers
`IsSwimming` and `IsMounted` from, so it cannot disagree with them about the same frame.

### `Dismount` and `CancelShapeshiftForm`, because our own port calls them

`pfUI/modules/autoshift.lua:45` answers `ERR_CANT_INTERACT_SHAPESHIFTED` with
`if IsMounted() then Dismount() else CancelShapeshiftForm() end`, and grom's log carries
`attempt to call global 'Dismount' (a nil value)` from exactly there — a port written against verbs
this client did not have.

Both were on `compat/classic_api/state.rs`'s not-built list for a reason that turned out to be
answerable: each needs the **spell id** behind a state the engine reports as a flag
(`UNIT_FIELD_MOUNTDISPLAYID`) or an index (`SelfMovement::shapeshift_form`), and the player's aura
list carries spell ids and nothing about what each aura *is*. The missing half was one derivation —
`EffectApplyAuraName` 78 (`SPELL_AURA_MOUNTED`) and 36 (`SPELL_AURA_MOD_SHAPESHIFT`), now on
`AuraState` beside `channeled`, which is derived the same way. Each verb is then the aura it names
cancelled by id, which is what the reference's own right-click on the buff does.

Not gated on `aura::cancel_authorized`, unlike `CancelPlayerBuff`: that gate is the reference's
check inside *that* verb, the server makes its own decision about a cancel it is sent, and a mount
whose aura is not flagged `AFLAG_CANCELABLE` would otherwise be undismountable with no way to tell
why.

### SoftSpoken read the same zone line over itself, and the cut it spends was a frame late

grom: *"softspoken was repeating zone readouts over and over unless I manually removed them from
queue."*

1.12 has no verb that stops a playing sound, so every voice-over addon uses the one primitive there
is: `SetCVar("MasterSoundEffects", 0)` then `..., 1)`, whose *enabling* edge walks the live instance
list and stops each node (`0x457500` → `0x7a6570` → `0x7a67a0`). SoftSpoken's
`SoundUtils:StopSound` is exactly those two lines, and its `SoundQueue` spends them twice over: to
duck the game's NPC dialogue while it speaks, and — this report — to stop its **own** clip before
replaying one, which `StopKeeping` does and comments on ("it replays from the start when Advance
next reaches it, since the client has no seek").

We had made the toggle stop things, and then had to exempt `PlaySoundFile` audio from it because
stopping that silenced SoftSpoken outright: the addon spends the toggle and then plays its own
file, so a cut that reached files took the very line the toggle made room for. That exemption is
why `StopKeeping` stopped nothing, and the doc for it said as much — *"if the overlapping-replay
symptom returns, this is why."* It returned.

The ordering was the thing, not the exemption. The reference stops **inside** the second `SetCVar`,
between the addon's two calls; ours was armed by the `CvarChanged` observer, which fires at a
command flush a frame after the Lua pass that wrote it — by which time `drain_ui_sounds` has
already started the new clip. So the cut now rides the **sound queue** as a `SoundRequest::CutEffects`
pushed from the one CVar store that sees both the old and the new value, and the drain spends it in
call order: cut, then play. That path stops files; the deferred observer path still spares them,
because a cut that late can only hit the new one. Both answers are in
`kit::stopped_by_reenable`, and both were paid for by a report.

### What the map's own frame cost measures, with nothing found

grom: *"The map is also running pretty laggy even with the addon off."* Measured, and I cannot
reproduce it. `ui-worldmap` with a driver panning and zooming the canvas every frame:

| | mean | p50 | p95 | p99 | max |
|---|---|---|---|---|---|
| 1100x800, no addons | 2.90 | 2.90 | 3.24 | 3.47 | 3.81 |
| 1100x800, his addons | 6.41 | 5.27 | 6.92 | 11.06 | 491.75 |
| 2560x1440, his addons | 5.43 | 5.30 | 6.21 | 6.71 | 21.04 |

The UI pass is 2.9 ms of the 1440p frame over 3,806 quads (convert 854 us, Lua tick 734, resolve
657, extract 381, mesh 235), one layout solve a frame, and 0 glyph-sheet resets. The 491 ms outlier
is a single `pipeline compiled LIVE` — a shader lane the warm menagerie has no arm for — and not
the map.

His own session agrees: 11 `frame hitch:` lines in an hour, every one of them at world entry
(`quest_markers`, `redress_player_looks`, `terrain_stream`, `glue_booth`, `lava_light`), the three
largest being the loading screens, and **zero** live pipeline compiles. So the thing to pin down
next is which "laggy" it is — a sustained cost, or motion trailing the input, which would be the
zoom ease's 0.29 s half-life rather than a frame cost.

## 2026-11-05, second session: every `<OnLoad>` in the interface read text widths as 0

grom, with ATSW2 finally loading: *"okay atsw2 is loading now, but barely functioning."* Its sort
row was the visible part — `Sort by: ◉ Catego⟨Difficulty⟩ry ◯ Name` — and chasing that one
overlapping label landed on something that had nothing to do with the addon.

`seat_text_measurer`'s own comment says why it exists: *"so `GetStringWidth` right after `SetText`
measures … seated before the manifest loads, **for every `<OnLoad>`**"*. It was not being seated.
`UiFontAtlas` is inserted by an `Update` system through `Commands`, so it appears at the next
command flush — and `load_ingame_ui_on_world_entry` is an exclusive system on the `InWorld` state
transition, which comes **first**. `seat_raster_seam_for_load` took its `let Some(atlas) = … else
{ return }`, and the VM loaded the whole interface with no measurer behind
`measure::ensure_measured`.

So for all of FrameXML and every addon, `FontString:GetWidth()`, `GetHeight()` and
`GetStringWidth()` answered **0** for a string that plainly had text. The reference measures inline
and always knows (`0x79e510` → `0x772890`). ATSW2's line 1642 is the case that showed:

```lua
ATSWNameSortCheckbox:SetPoint('LEFT', ATSWDifficultySortCheckbox, 'RIGHT',
                              ATSWDifficultySortCheckboxText2:GetWidth()+5, 0)
```

which stored **5.0** instead of 53.8, and drew "Difficulty" across "Category".

**Why it never looks like this.** Nothing errors, nothing logs, and by the time anything asks, the
widths are all correct — the measure is taken on the next read, after the load. The only reads that
are wrong are the ones taken *during* an `<OnLoad>`, and what they leave behind is a stored
geometry nobody recomputes. The three probes that named it, in order, each cheap:

1. Is it the geometry or the drawing? `GetPoint()` on the misplaced frame — a stored offset of 5
   where the label measures 48.8 says the arithmetic ran on a zero.
2. Re-run the addon's own `<OnLoad>` from a capture eval (they are globals). Same code, same frame,
   right answer ⇒ the difference is *when*, not *what*.
3. One `eprintln!` in `region::measured_wh` when a FontString with text answers 0, printing
   `model.measurer.is_some()`. It printed `measurer=false`.

`ensure_font_atlas(&mut World)` is now `init`'s body for a caller holding the world, and a world
that still cannot build one warns instead of loading the interface in silence. The check that it
stays fixed is a walk of `UIParent` in a live capture counting FontStrings that have text and
measure 0: dozens before, **0** after.

The class to watch: **a resource another system inserts through `Commands` is not there for an
exclusive system running on a state transition.** Anything the UI load needs must be built by the
load, not awaited.

### The map's glide is a setting, because two reports bracketed one guess

The same constant was reported from both sides — "slippery" on the 4th, *"its the maps motion that
is laggy"* on the 5th — which is the signal to stop guessing and hand it over. `mapMotionSmoothing`
(Options → Interface, 0–100 in tens, 0 reads "Off") scales the one half-life both the pan and the
zoom ease on, `7 / (pct/100 × 0.30)`. Measured frames for one wheel notch to settle at 60 fps:

| 0% | 10% | **25% (ships)** | 50% | 100% |
|---|---|---|---|---|
| 1 | 17 | **42 (0.70 s)** | 84 | 167 |

What he had played was 167. The top of the slider is still that, deliberately — it is the slowest
anyone could want — and the default is a quarter of it. One rate drives both axes because a zoom
that settles while the pan is still drifting reads as the pan being broken. A drag still writes the
scroll directly and never eases.

### `$WOW_CAPTURE_SPELLS`: seat a real spellbook in a capture

A capture never logs in, so its spellbook is whatever a fixture hardcodes — and a whole class of
addon is driven by what is *in* that book. ATSW2 finds the player's professions by walking tab 1
and matching each spell's icon against its own thirteen-leaf `Professions` list, so with no
profession spell seated it finds nothing, draws no tab and switches nothing, which is
indistinguishable from the defect being chased. `$WOW_CAPTURE_SPELLS=<id>[,<id>…]` adds spells to
whatever book the fixture seats, rather than replacing it. The realm's own ids are in the comment
beside it: Survival 46050, Jewelcrafting 30220, and 1.12's Alchemy 2259, Blacksmithing 2018,
Cooking 2550, Enchanting 7411, Engineering 4036, First Aid 3273, Leatherworking 2108, Tailoring
3908, Smelting 2656. Seat a handful of **recipe** ids with the opener and the window comes up with
a real list, which is the only way to photograph one of these addons offline.

## A second profession's opener updated the book instead of reopening it

grom: *"nothing happens when I click another tab."* Advanced Trade Skill Window's side tabs are the
whole reason it exists, and their `<OnClick>` is two lines:

```lua
if this.Name ~= ATSW_Profession[ATSW_realm][ATSW_player] then
    CastSpellByName(this.Name)
```

Everything up to the cast was right — the tab scan builds five correct tabs with their names and
icons, the saved profession key resolves, the opener resolves through the book, and
`send_spell_cast` intercepts it as a profession opener (`0x6e4bce`) and sets the open skill line.
What was wrong was the **event**. `feed_trade_skill` fired one event per *change*: a first open was
`TRADE_SKILL_SHOW` and everything after it `TRADE_SKILL_UPDATE`. ATSW2's update arm is
`UpdateCount = UpdateCount + 1` and nothing else; it rebuilds on `TRADE_SKILL_SHOW` alone, and its
show arm is explicitly written for the window **already being up**:

```lua
elseif event == 'TRADE_SKILL_SHOW' then
    if UIParent:IsVisible() then
        if ATSWFrame:IsVisible() or ATSWCSFrame:IsVisible() then … CloseCraft() … end
```

so the book swapped underneath it and nothing redrew.

The open is `0x4fc910`, and it reads cleanly:

```
4fc913  call 0x4fc890                  ; drop the old list
4fc918  cmp  esi, [0xbde040]           ; the line already open
4fc91e  jne  0x4fc935
4fc92a  mov  ecx, 0x13b                ;   → TRADE_SKILL_CLOSE, and return
4fc94c  cmp  [0xbde064], esi           ; the last line shown
4fc95a  or   eax,-1 … [0x84dd60/64/68] ;   → different: reset the three filters
4fc985  call 0x4fca20                  ; rebuild
4fc997  jbe  0x4fc9a4                  ; the rebuilt count at [0xbde04c] is 0 → no event
4fc999  mov  ecx, 0x139                ;   → TRADE_SKILL_SHOW
```

Three rules, all of them ours now, in `book_event`:

- **one event per open, not per change** — a changed line while a book is up is a fresh
  `TRADE_SKILL_SHOW`; `TRADE_SKILL_UPDATE` is a change *within* one open book (a filter, a fold, an
  item count);
- **the opener is the window's toggle** — casting the profession already open closes it, which is
  exactly what ATSW2's `this.Name ~=` guard is there to avoid tripping;
- **an empty rebuilt list signals nothing** — the line is open, no window appears. Written over the
  list about to be pushed rather than as the literal count read, because ours can be a frame late
  where the reference builds its list inside the open call: a book that arrives empty and fills next
  frame still fires exactly one show, on the frame it fills.

`0x4f6000` is the Craft window's same function, keyed on the craft type at `0xbdcfb8` instead of a
skill line and with no empty guard; both of its rules are in `feed_craft` and `open_trade_skill`
too, since `CRAFT_SHOW` is the arm ATSW2 uses for Enchanting.

The filter reset on a line change was already right — `set_trade_skill` keys it on
`trade_skill_last_line`, the `0xbde064` above.

Verified end to end offline, which `$WOW_CAPTURE_SPELLS` is what made possible: Blacksmithing open
with 24 recipes, `ATSWFrameTab3:Click()`, and the window comes back `title=Cooking line=Cooking
rows=9` with the check moved to tab 3. Before the fix the same click left the title on
Blacksmithing.

### Skin parity with version 1, measured rather than eyeballed

grom, once the tabs worked: *"Tho skin hasn't applied like it did the same for atsw1 and its
missing all of the queue buttons."*

**The queue buttons are not missing — version 2 does not have them.** Version 1 carries *Queue All
/ Create All / Queue / Process Queue / Empty Queue*; version 2 replaced the whole queue with a
**task list**, and its own README says so: *"Selected recipe can be placed into the task list for
later craft by clicking on the 'Task' button."* Its bottom bar is four buttons — Reagents, Amount,
Task, Create — in the upstream screenshot too. Driven offline (select a recipe, `ATSWTaskButton:Click()`
twice) the rows, their counts and their delete buttons all appear where they should. Its options are
`/atsw config`, not a button.

**The skin gaps were real, and a probe named them instead of a comparison by eye.** Walk every
visible region under `ATSWFrame` and report any texture still pointing at stock art: pfUI's
`StripTextures` sets each region's texture to nil, so anything left either was never visited or was
re-set afterwards. Fifteen before, ten after, and the five that went were the gaps:

| leftover | what it looked like |
|---|---|
| `ATSWTaskScrollFrameBackground` ×2 `UI-ClassTrainer-ScrollBar` | two outlined boxes floating at the window's right edge, over the world. A **second** ScrollFrame that exists only to hold the task list's scrollbar art; stripping `ATSWTaskScrollFrame` does not reach it |
| `ATSWAttributesButton` Up/Down/Highlight | the one stock checkbox among pfUI's, never skinned |

The five that stayed are all intentional: the profession background art (upstream has it, and the
addon re-sets it on every open), the radio dots and the list highlight (version 1 keeps both), the
category `+`/`-` (the addon's own icon slot, shared with the recipe icon — a skin cannot tell them
apart without overriding `SetTexture` on a region the addon also *reads*), and a profession tab icon.

Two more from reading version 1's skin beside this one: the **rank bar**, which unskinned is a
637x17 slab pinned under the title because the window's own art covers all but its right end —
version 1 answers that by resizing it to a 12 px pfUI bar with its own backdrop, so this does the
same with version 2's geometry — and the **task delete buttons**, which inherit `UIPanelCloseButton`
and therefore want `SkinCloseButton`, not `SkinButton`: the latter leaves a correct but empty box
where the addon draws a red X.

**Two more after he looked at it:** *"make it inherit pfui font colors or something because that is
super hard to read, for the right panel obviously, I still want recipes colored by difficulty"* and
*"let's remove the background art on the left, looks goofy."*

The task rows were the right panel's only difficulty-coloured text, and the ramp is dark orange
through red — fine on the left list over the list's own dark backing, unreadable on the stripped
right half with the world showing through. They take pfUI's font outlined and white now; the recipe
list keeps the ramp. Both the write **and** the restore had to be answered: `ATSW_UpdateTasks`
repaints every row on each bag, craft and task change, and the template's `OnLeave` puts back
`this.R/G/B`, which that same function sets.

The background painting is `ATSWBackground` (one of thirteen per profession off `ATSW_Background`,
vignetted by `ATSWBackgroundShadow`) — the one piece of this window version 1 has no counterpart
for. **Hidden, not blanked**, because the addon re-sets the texture on every open and every
profession switch; `Hide` survives both, and a `hooksecurefunc` on `ATSW_UpdateBackground` is belt
and braces. Nothing anchors to either texture, so nothing moved.

## A tooltip the addon sized itself was re-sized out from under it every frame

grom, with a screenshot: *"the tooltip box when using atsw2 is not drawing correctly for some
reason."* In the shot the plate's border wraps the recipe's name and stops; the rest of the
tooltip's text hangs outside it over the window, and one line is two strings drawn on top of each
other — `Required reagents:` with `Bags   Bank   Alts` sitting on it.

Both are one defect, and it is ours.

### The rule the reference keeps

A `GameTooltip` auto-sizes from its lines in `0x530640`, which measures each line (`0x772890`) and
writes the plate. Scanning `.text` for `call` relocations to it finds **six** call sites —
`0x52ad59`, `0x52b029`, `0x52e5ae`, `0x52f869`, `0x530615` and `0x530aad` — all inside the tooltip's
own code, and the last of those is `Show` (`0x530a80`). **None is in the frame pump.** So the
reference re-sizes a tooltip when its content changes and when it is shown, and at no other time: a
`SetWidth`/`SetHeight` written after that call stands until the next one.

benilla auto-sizes in a pre-pass of every `resolve` instead (`script::tooltip::layout_tooltips`),
because that is where the text measures are. That is a fine place to *compute* it and the wrong
rule for *when*: the pre-pass overwrote the explicit size on the very next frame. Ten lines of Lua
prove it on their own, no addon involved:

```
tip1  SetWidth/SetHeight after Show   immediately 350.0 x 170.0 | a few frames later  23.8 x 33.3
tip2  SetWidth/SetHeight before Show  immediately 350.0 x 170.0 | a few frames later  23.8 x 33.3
```

ATSW2 builds its recipe tooltip by hand — its own line pool, its own `AddDoubleLine`, a
`ClearLines` that shadows ours — and sizes the plate itself at the end:
`Tooltip:Show()`, then `SetHeight(NumLines * 18 + 12 - …)`, then `SetWidth(MaxLineWidth)`, which is
floored at 350 (`AdvancedTradeSkillWindow2.lua:5913-5920`). Losing that width is both symptoms at
once: the backdrop collapses to the one blank line the addon pushed through our `AddLine`, and
every right column, anchored `RIGHT, -10` to the plate, lands on top of its left column.

### The fix

`TooltipState::authored_size`: set by `SetWidth`/`SetHeight` through the existing
`note_authored_size`, cleared by any content change (`clear_content`, `append_line`), by
`SetMinimumWidth`/`SetPadding`, and by `Show`. `layout_tooltips` skips a plate that carries it —
size and right-column flush both, since the reference's resize is all-or-nothing and simply does
not run again.

Clearing it on `Show` is not a detail. pfUI (`modules/addons.lua:245`) and pfQuest
(`config.lua:634`) both call `GameTooltip:SetWidth(…)` *before* `Show`, where the reference's resize
overwrites it — those calls are no-ops on a real client, and honouring them would freeze the shared
`GameTooltip` at 180 or 100 px wide for every hover afterwards. Two tests pin both halves, and
`unmeasured_lines_hold_declared_size` already covered the third case (a declared size holding until
the measures land).

Measured after, driving ATSW2's own `OnEnter`: plate **350.0 x 81.7**, `Required reagents:` at
x=566 and `Bags   Bank   Alts` at x=798 — 232 px apart, where before they shared a pixel column.

### The right-hand pane was black text on a dark panel

*"can we make the font on the right like yellow like the title or white so it's readable?"*

Measured rather than guessed — `GetTextColor()` on each string of that pane:

| string | colour | |
|---|---|---|
| `ATSWRecipeName` | `0/0/0` | the item's name, 17 pt, no outline |
| `ATSWTool1Text` | `0/0/0` | the tools line |
| `ATSWCostText`, `ATSWCraftDescription` | `0/0/0` | |
| `ATSWToolsLabel`, `ATSWReagentsLabel` | `1/0.82/0` | already right |
| `ATSWReagent1Title` | `1/1/1` | |

They are **black** by the addon's own design — `ATSWFont` and `CostFont` declare
`<Color r="0" g="0" b="0"/>` and the tool template's `<NormalFont>` does too — because the addon
paints this pane over its own light parchment. That parchment came off last round at his request,
so the black now sits on a dark pfUI backdrop. The skin repairs what the skin broke: the name goes
yellow like the title, the rest white.

The tools line needed more than a colour write, because it has three writers: `ATSW_ShowRecipe`
paints it `SetTextColor(R, 0, 0)` where `R` is 1 only when the tool is **missing**, the template's
`OnEnter` paints it white, and its `OnLeave` paints `(this.R, 0, 0)` back. Rather than chase all
three, the string's own `SetTextColor` is wrapped to send black to white and leave every other
colour alone — so a tool you lack is still red, which is the only thing that colour carries.

### A border for the task list

*"would also love to see some sort of border around the queued task box because its a little hard
to distinguish right now."*

`ATSWTaskScrollFrame` is the box's geometry (L=625 R=981 T=375 B=260 against a window of L=279
R=1047 T=722 B=210) but it is **not** the rows' parent and it is not shown: version 2 scrolls the
list itself and parents every `ATSWTask%d` to `ATSWFrame`, exactly as it does with the recipe rows
and `ATSWListScrollFrame`. A backdrop on a hidden frame draws nothing, so the panel is its own
frame anchored to that rect, held one frame level below the rows so it sits behind them.

### Driving ATSW2 in a capture needs version 1 out of the way

Both addons are installed and **both use the `ATSW` prefix** — `ATSWFrame`, `ATSWRecipe1`,
`ATSW_RECIPES_DISPLAYED`. A capture loads every folder under `AddOns/` regardless of what the
player has enabled, so version 1 took the globals and `getglobal("ATSWRecipe1")` answered nil while
a perfectly good trade-skill window was on screen — version 1's. `BENILLA_HOME=<scratch>` with an
`AddOns/` of symlinks to every folder but `AdvancedTradeSkillWindow`, and a `saved` symlink beside
it for `WOW_CAPTURE_SAVED`, gives a deterministic version-2 run without touching the player's
install.

## A `<BarTexture name=…>` never reached `_G`, and it broke crafting

grom, with the log and two screenshots: *"saw a bunch of errors when actually crafting"* and
*"crafting in progress bar also didn't go away when completed."* One defect, ours, and the second
symptom is a consequence of the first.

The log carries the same raise once per craft, seven in a row three seconds apart:

```
ui_script: runtime error: ...AdvancedTradeSkillWindow2.lua:2673:
    attempt to index global `ATSWProgressBarTexture' (a nil value)
stack traceback:
    ...AdvancedTradeSkillWindow2.lua:2691: in function 'ATSW_OnEvent'
```

### Where the name was lost

`<BarTexture>` is a Texture element in the schema, and the reference's StatusBar `LoadXML`
(`0x782ef0`) builds the fill through the shared texture constructor — which registers the name like
any other region's. benilla instead built the fill from inside `SetStatusBarTexture` and read only
`file=` and `<Color>` off the element, so `name=` was dropped on the floor. Four of the five
`<BarTexture>` elements in this install declare one:

```
ATSWProgressBar      <BarTexture name="$parentTexture" …>   ATSWProgressBarTexture
ATSWRankFrame        <BarTexture name="$parentBar" …>       ATSWRankFrameBar
QuickHealHealingBar  <BarTexture name="QuickHealHealingBarTexture" …>
QuickHealHealingBarPost …
```

Named now, both ways, as a Button's state textures already were: the region registry for
`GetName()` and `_G` for `getglobal` and a sibling's `relativeTo`. A declared-but-paintless
`<BarTexture name=…>` still builds its region, since the object exists in the reference whether or
not it has art. No stock FrameXML status bar names its fill — `CastingBarFrame`, `MainMenuExpBar`,
`ReputationWatchStatusBar`, the unit-frame health bars and `MirrorTimer1StatusBar` all answer
`nil` — so nothing in the base interface gains or collides with a global.

### Why one nil global stopped the progress bar

ATSW2's `SPELLCAST_START` arm does four things in order
(`AdvancedTradeSkillWindow2.lua:2641-2694`):

```lua
ATSW_InitializeProgressBar(Processing.Delay, Processing.Delay + CastTime)  -- shows it, Working = true
ColorizeProgressBar()                 -- ATSWProgressBarTexture:SetVertexColor(R, G, B)  <- raised
Processing.Delay = GetTime() - Processing.Delay
ATSW_StartProcessing()                -- never ran
```

So the bar was *initialised and shown*, then the raise cut the frame before anything that drives or
ends it. `ATSW_StartProcessing` never set `Processing.Active`, never registered
`SPELLCAST_INTERRUPTED`; `ATSW_StopProcessing` — the only thing that clears `Working` and calls
`ATSWProgressBar:Hide()` — was therefore never reached. The queued task sat at `00:21` with its
Stop button, exactly as in the screenshot. And because the arm is guarded by
`if arg1 == Processing.Recipe and not Processing.Active`, a false `Active` let every subsequent
craft re-enter and re-raise: that is the seven log lines.

The colour it was reaching for is ATSW2's smelting tint — the bar takes the ore's own colour, copper
`0.72/0.45/0.20` through elementium `0.78/0.73/0.86`, and `1/0.82/0` for everything else.

### The reagent names under the icons

*"lets make the reagents text match the white so it is also readable."*

`ATSWReagentFont` sets no colour, and the table in the previous section measured
`ATSWReagent1Title` at `1/1/1` — correct, and misleading. A capture has no server and so no item
links, and `ATSW_ShowRecipe` paints the title only inside `if RLink then`:

```lua
-- ButtonTitle:SetTextColor(R, G, B, A) -- Colored title
ButtonTitle:SetTextColor(0, 0, 0, 1) -- Black title
```

(line 4575, the addon's own quality-coloured version commented out above it). In play the link is
there, the line runs, and the name goes black like the rest of the pane. The same `SetTextColor`
wrapper the tools line uses answers it wherever it is called from. The lesson is the one
[`benilla-invented-fixture-hid-the-bug`] keeps teaching: a measurement taken with the server's half
of the data missing can read as a clean pass on exactly the thing that is broken.

### Measured after

```
ATSWProgressBarTexture     GetName() = ATSWProgressBarTexture   == ATSWProgressBar:GetStatusBarTexture()
  SetVertexColor(0.72, 0.45, 0.20)   ->  GetVertexColor 0.72/0.45/0.20
ATSWRankFrame fill name    = ATSWRankFrameBar
ATSWReagent1Title          black -> 1/1/1     red stays 1/0/0
ATSWTool1Text              black -> 1/1/1     red stays 1/0/0
```

A capture cannot open the trade-skill window without a server, so the rows, tool buttons and
reagent buttons — which `ATSW_Show` builds behind an `InitializedOnShow` flag — have to be asked
for directly: `pcall(ATSW_CreateListButtons)` from `WOW_CAPTURE_SETUP`. The skin's own
`hooksecurefunc` on that function then applies the rest, which is the path the live client takes
too.

## Re-measuring the three updated DLLs: nampower, UnitXP_SP3, ClassicAPI

grom, 2026-11-06: *"just updated classicapi.dll, nampower, and unitxp, so make it so our client has
all the up to date functions and cvars."* The three builds beside `WoW.exe` carry COFF
`TimeDateStamp`s of 2026-08-22, 2026-08-15 and 2026-11-05. Re-measured rather than assumed, each
against the thing with evidence behind it.

### How each surface was read

**nampower** publishes its own names in its string pool, and the `Usage:` line of every function
that can be called wrongly:

```sh
strings -n 3 nampower.dll | grep -oE '^NP_[A-Za-z0-9]+$' | sort -u    # 49 CVars
strings -n 6 nampower.dll | grep -i 'usage:' | sort -u                # the arities
```

Both sets came back **identical to what this tree already has**: 49 of 49 `NP_*` CVars registered
in `cvars.rs`, and all 63 functions upstream's `SCRIPTS.md` lists already installed. Two names in
the usage strings look new and are not — `GetItemCooldown` and `GetSpellCooldown` appear only
*inside* the `Usage:` text of `GetItemIdCooldown`/`GetSpellIdCooldown`, never as standalone
registration strings, so they are a stale spelling in an error message rather than a function.

**UnitXP_SP3** is packed: `strings` on it returns three-character noise, and `dll-surface.py`
finds zero pointed-at names, which is the signature of a compressed image rather than of a DLL
with no API. Its surface therefore comes from the upstream wiki (konaka/allfoxwy) plus the one
oracle that cannot be stale — the call sites in the installed addons:

```
21 distanceBetween   8 inSight   5 behind   3 target nearestEnemy   2 target mostHP
 2 target nextEnemyConsideringDistance   1 target worldBoss   1 target nextEnemyInCycle
 1 target previousEnemyInCycle   1 target previousEnemyConsideringDistance
 1 target nextMarkedEnemyInCycle   1 target previousMarkedEnemyInCycle   1 debug breakpoint
```

**ClassicAPI** turned out to carry its whole Lua half *inside the DLL*. `.rsrc` holds five gzip
blobs, each a plain container: decimal byte lengths one per line, a blank line, then the files
concatenated in the order their paths appear in the string pool (`!!!ClassicAPI\…`). 173 files for
the main addon, 21 for `ClassicAPI_DebugTools`, 3 for `ClassicAPI_EventTrace`. That is the
authoritative spec for *this exact build* — no guessing from a wiki — and it is what the ClassicAPI
work below is transcribed from. The recipe is worth keeping: it is the same shape as
`benilla-octo-exe-patches-are-readable`, and the extraction is forty lines of Python.

### nampower: the four events that were missing

Functions and CVars were already complete, so the gap was events. Of upstream `EVENTS.md`'s list,
this tree fired all but five; `SPELL_DELAYED_OTHER` upstream documents as **never firing** (the
server sends the pushback packet only to the affected player), so it needs no producer. The other
four are now built:

| event | where | note |
|---|---|---|
| `BUFF_ADDED_OTHER`, `BUFF_REMOVED_OTHER` | `ui_aura.rs`, `AuraEdge::OtherBuff` | the helpful half of every *other* unit |
| `KEY_DOWN`, `KEY_UP` | `bindings.rs`, `key_event_code` | every key, before every ownership gate |

The buff pair was previously argued *against* in this tree, on cost: diffing the helpful half of
every streamed unit on every aura edge, for events nothing registered. That argument is answered
rather than overruled — both are gated on `UiScript::has_listener`, the same lookup
`GetFramesRegisteredForEvent` reads, which is also what upstream now recommends in place of its own
`NP_Enable*Events` CVars ("registering the event is preferred"). With nothing registered the per-unit
map is never filled and is dropped the moment the last listener goes; a later re-register seeds
from first sight and fires nothing, like every other seed in that file.

`KEY_DOWN`/`KEY_UP` fire **before** the typing gate, the eaten-key gate and the binding resolve,
because the mod's producer is a raw keyboard hook: it reports a key a focused edit box is
swallowing and the modifier keys themselves, neither of which reaches a binding. The code table was
already in this tree — `bindings/chord.rs`'s `key_code`, transcribed from the reference's binding
parser at `0x4886f0`, landed earlier with its own test and a comment saying it was *"the fact
`KEY_DOWN`/`KEY_UP` were blocked on"*. The consumer is `SuperCleveRoidMacros`' `[keydown:X]`
conditional, whose own table agrees with it everywhere it matters: `a=65 … z=90`, `0=48 … 9=57`,
`space=32`, `escape=512`, `enter=513`, `f1=768 … f12=779`, and the modifier keys as 0/1/2.

**One open question, written down rather than papered over.** That same consumer table has
`tilde=256` and `numpad0=257 … numpad9=266`, where the parser puts `NUMPAD0` at `0x100` (=256) and
has no `TILDE` at all — the client's key-name table at `0x846c20` contains `SPACE`, the five numpad
operators, the specials and `CAPSLOCK`/`NUMPADEQUALS`/the wheel names, and no tilde. So either
nampower numbers that one bank itself, or the addon's table was a guess. The traced client table is
what ships, because it is the one with evidence; `[keydown:numpad3]` is the thing to re-measure if
it ever matters.

### UnitXP_SP3: the scan had to become synchronous, and that was a live bug

Every `UnitXP("target", …)` mode this client built queued a `SelectionRequest` for the app to
drain later in the frame. That is wrong for this verb, and the consumer shows exactly how:

```lua
-- SuperCleveRoidMacros/Core.lua:2884-2900, and Conditionals.lua:9670-9685
for i = 1, 50 do
    found = UnitXP("target", scanMode)
    if not found then break end
    local currentGuid = CleveRoids.GetGUID("target")     -- read back on the next line
    if firstGuid == nil then firstGuid = currentGuid
    elseif currentGuid == firstGuid then break end        -- "we have cycled" → stop
    ...
end
```

The mod selects **inside the call**, so that loop walks the whole cycle in one Lua frame. A queued
selection answers a frame late, so every pass read the *same* unit, `currentGuid == firstGuid` hit
on pass two and the scan reported one enemy however many were standing there — silently, with no
error and a truthy return. `nearestEnemy` had shipped that way.

The fix is the bargain `TargetByName` already strikes (`Model::named_targets`): the app publishes
the pool, the VM picks from it, `"target"` is overridden for the rest of the Lua frame and the
selection rides `SelectionRequest::ByGuid`, so the GUID answered and the GUID committed are the
same by construction. `target::scan::feed_unitxp_scan` publishes the TAB scan's own enemy
candidates — best first, on-screen tier then off-centre + distance with the fighting-me bonus, so
"nearest" means here what it means for `TargetNearestEnemy` — as full `UnitState` snapshots built
by `ui_unit`'s own builder, so a pooled unit and a token naming the same unit cannot disagree. It
is gated on `Model::unitxp_scan_asked`, latched by the first call, so a client with no addon that
uses it walks nothing.

Every mode is now built, where four of nine were before:

| sub-command | rule |
|---|---|
| `nearestEnemy` | the pool's first entry, which is `TargetNearestEnemy`'s own pick |
| `mostHP` | the highest current health, ties by the pool's order |
| `worldBoss` | a cycle over the rank-3 entries (`UnitClassification`'s `"worldboss"`) |
| `nextEnemyInCycle` / `previous…` | a cycle in pool order |
| `nextEnemyConsideringDistance` / `previous…` | banded 0–8, 8–25, 25–`farRange`, then pool order inside the band |
| `nextMarkedEnemyInCycle` / `previous…` | **kept on the app queue**: its board is `GroupState::raid_targets`, which covers every streamed marked unit rather than only the attackable ones inside the scan's 41 yd, and nothing reads `"target"` back from it in the same frame |
| `rangeCone` | stored, **not wired** — it narrows the mod's candidate cone, which here is the scan's own frustum pull, app-side and not a per-call knob |
| `farRange` | stored and honoured by the banded cycle; the mod's own 26..=60 clamp, default 41, which is also this client's `TAB_RANGE` |
| `disableInCombatFilter` | accepted; benilla's scan never had the rule it removes |

The cycle steps from a cursor the VM keeps (`Model::unitxp_cycle`), **not** from the selection,
because inside such a loop the selection is still a frame behind; a cursor whose unit has left the
pool restarts the cycle, as the mod's does.

The remaining commands landed with it:

- **`behindThreshold("set", v)`** is real rather than stored, because the feed changed shape to
  make it so: `UnitReach` published two *verdicts* (`player_at_its_back`, `at_player_back`) and now
  publishes the two **angles**, with the comparison moved into the reader. π/2 — the mod's default
  — is the rear hemisphere, which is what vmangos enforces for the abilities that care
  (`!HasInArc(M_PI, attacker)`), so the unset value is the behaviour `[behind]` always had.
- **`timer` arm/disarm/size** rides the one timer queue this VM has (`classic_api/timer.rs`,
  drained by `UiScript::tick`) rather than growing a second: one queue, one drain, one place for a
  scheduling bug. The callback is looked up **by name at fire time** and passed the timer id, which
  is the mod's contract.
- **`notify`** reaches winit's `request_user_attention` on the primary window
  (`window_attention.rs`). Both of the mod's spellings reach that one request: it *is* the taskbar
  flash on Windows, the dock bounce on macOS and the urgency hint on X11/Wayland, and there is no
  portable system beep — a client that played a sound through its own mixer would be claiming to
  have played the desktop's alert when it had not.
- **`version`** answers the measured COFF stamp of the build this port tracks (`1786777259`,
  2026-08-15) and a descriptive string; **`performanceProfile("get")`** a plain sentence, which is
  all anything does with it; **`debug("breakpoint")`** nil, and the *not raising* is the contract —
  the one call site in this corpus is a commented-out line kept for hand-editing
  (`pfUI-addonskinner/skins/Clique.lua:49`) and an uncommented one would take the rest of that skin
  with it.

### ClassicAPI: the `Blizzard_SharedXML` utility layer

With the DLL's own addon extracted, the gap is measurable rather than guessable. Of the 965 global
names that addon defines, a live VM with the whole corpus loaded already answered all but 898 — and
those 898 are overwhelmingly **one of two things**: a localization string (seven locale files, ~325
names each), or a *subsystem* — scroll boxes, the menu system, pools, layout frames, secure state
drivers, data providers, the interface-options panel. Those are hundreds of mixins over widget
behaviour this client models differently, and a half-built one is worse than an absent one.

What is left between those two is the part this round closes: the pure helpers that carry no engine
state and are simply absent from 1.12. They are written from what each one answers, one Lua file
per topic under `compat/classic_api/lua/` (`math.lua`, `time.lua`, `tables.lua`, `color.lua`,
`textures.lua`, `strings.lua`, `functions.lua`).

| group | names |
|---|---|
| MathUtil (the rest of the file `math_ext.rs` started) | `MathUtil`, `CreateCounter`, `ClampMod`, `ClampDegrees`, `Wrap`, `NegateIf`, `DeltaLerp`, `FrameDeltaLerp`, `RandomFloatInRange`, `RoundToSignificantDigits`, `RoundToNearestMultiple`, `Sign`, `WithinRange`, `WithinRangeExclusive`, `ApproximatelyEqual`, `CalculateDistanceSq`, `CalculateDistance`, `CalculateAngleBetween`, `AccumulatorMixin`, `CreateAccumulator`, `GetTickTime` |
| TimeUtil | `SECONDS_PER_*`, `HOURS_MINUTES_SECONDS`, `MINUTES_SECONDS`, `SecondsToMinutes`, `MinutesToSeconds`, `ConvertSecondsToUnits`, `SecondsToClock` |
| TableUtil | `CopyTable`, `CopyTableSafe`, `MergeTable`, `tIndexOf`, `SafePack`, `SafeUnpack`, `SafeLength` |
| ColorUtil / Color | `COLOR_FORMAT_*`, `ExtractColorValueFromHex`, the four `CreateColorFrom*HexString`, `CreateColorFromBytes`, `AreColorsEqual`, `IsRGBAEqualToColor`, `GetClassColor`, `GetClassColorObj`, `GetClassColoredTextForUnit`, `RGBToColorCode`, `RGBTableToColorCode`, `WrapTextInColorCode`, `WrapTextInColor` |
| TextureUtil | `TextureUtil`, `TextureKitConstants`, `GetTexCoordsByGrid`, `CreateTextureMarkup`, `CreateSimpleTextureMarkup`, `CreateAtlasMarkup` |
| StringUtil / TypeUtil | `StringUtil`, `ConfirmationStringMatches`, `ConfirmationEditBoxMatches`, `UserInputNonEmpty`, `UserEditBoxNonEmpty`, `StringSplitIntoTable`, `StringContains`, `ValueToBoolean`, `StringToBoolean` |
| EnvironmentUtil / FunctionUtil (ErrorUtil is `debug_ext.rs`'s, below) | `nop`, `InGlue`, `GenerateClosure`, `GenerateFlatClosure`, `GetValueOrCallFunction`, `ExecuteFrameScript`, `CallMethodOnNearestAncestor` |

Three details that a reimplementation from the name alone would get wrong:

- **`SafePack`/`SafeUnpack` exist because a plain `{...}` loses a nil.** The pair records the
  count under `n` and reads it back.
- **`StringContains` is a plain find, not a pattern one**, so `StringContains("a+b", "a+b")` is
  true and `StringContains("aab", "a+b")` is false.
- **`GetClassColor` needs `RAID_CLASS_COLORS` to carry the colour methods.** FrameXML's rows are
  plain `{ r, g, b }`; without the methods and a `colorStr` the fourth return — the `"ffc79c6e"` a
  caller concatenates — is nil and `GetClassColorObj(...):WrapTextInColorCode(text)` has no method
  to call. The getters give each row both on first read, because that table does not exist when
  the file installs.

`tostringall` is defined with the rest of ClassicAPI's string library (`string_ext.rs`): one
`tostring` per argument, the count kept, a hole spelled `nil`.

`GetTickTime()` is new host state, not a helper: `__benilla_tick`, stamped by the tick with the
frame's own elapsed seconds. 1.12 publishes no frame delta at all, and `FrameDeltaLerp` is a
different curve without one.

### The addon-load warnings in grom's own log, classified

Twenty-three distinct lines across three sessions, and **none of them is a defect on this side**.
Recorded because "check the logs" should not have to be re-done:

| line | what it is |
|---|---|
| `BigWigs/Raids\Other\Nerubian.lua: not found` | the folder has `NerubianOverseer.lua`; BigWigs' own TOC names a file it does not ship |
| `QuickHeal/libs\AceDB-2.0\…`, `…ItemBonusLib-1.0\Locales\*` | those directories are empty in the package |
| `Gromissingcrafts/…\LibStub.lua` | the lib's XML sources a `LibStub.lua` it does not ship |
| `unknown template 'QuickHealMeleeDPSListEntryTemplate'` | QuickHeal inherits a template it never defines — ten times |
| `Couldn't find frame parent: QuickHealMTListEntryTemplate` | a `<GameTooltip parent=…>` naming a **virtual** template, which is not a frame |
| `unknown template 'TitanPanelIconTemplate'`, `'TitanPanelComboTemplate'`, `'IB_BaseFrame'`, `'OutfitDisplayFrame'`, `TitanPanelWIMButtonIcon`, `InfoBarFrame` | optional dependencies (TitanPanel, InfoBar, OutfitDisplayFrame) the player does not have installed; each addon's TOC lists them under `## OptionalDeps` |
| `BetterCharacterPanel: Couldn't find frame parent: InspectPaperDollFrame` (×45) | `Blizzard_InspectUI` is LoadOnDemand on a real 1.12 client too, so that frame does not exist when addons load. The reference behaves the same; `addons.rs` already collapses the run by shape for exactly this case |

The one that *is* ours — `Turtle_ShopUI`'s `SetOwner: unknown anchor 'BOTTOMRIGHT'` — is a separate
question (the reference's `SetOwner` takes `ANCHOR_*` names and the addon passes a bare point) and
is left where it is: it logs, it does not raise, and nothing about the shop window misbehaves.

### ClassicAPI's native half is mostly widget *methods*, and what of it the corpus calls

The DLL's registration table — `(char* name, void* fn)` pairs scanned out of `.rdata`/`.data`,
`scripts/dll-surface.py`'s own recipe — holds **308** names, and almost none of them is a global:
they are the methods of the Animation system, Cooldown, MaskTexture, SecureTypes and ModelScene,
plus a long tail of modern frame/region accessors. Probed against this client's own objects, the
gap is 21 on Frame, 4 on Button, 5 on Texture, 10 on FontString, 8 on StatusBar, 6 on EditBox and
3 on GameTooltip.

Intersected with what grom's hundred addons actually call, that list collapses to four, and the
counts are the whole argument:

| name | sites | verdict |
|---|---|---|
| `SetResizeBounds` | 10 | **built** — over 1.12's own `SetMinResize`/`SetMaxResize`, so the clamp a resize obeys is unchanged. Every site is behind `if frame.SetResizeBounds then` (AceGUI's 10.0 feature test), so this is the branch they prefer when it is there |
| `GetNormalFontObject` | 4 | **built** — and the real gap behind it was that 1.12's own `GetTextFontObject` (`0x7803b0`) was missing too, so that is what was implemented and the modern name aliases it |
| `IsEquippedItem` | 2 | **built** as a bare global, aliased to the `C_Item` member that already existed |
| `SetMotionScriptsWhileDisabled` | 2 | **deliberately not built** — both sites are behind `if frame.SetMotionScriptsWhileDisabled then`, so defining it without the hover behaviour behind it would send SoftSpoken down a path this client cannot honour. That is the guard doing its job |
| `SetAtlas` / `GetAtlas` | 13 / 1 | **built for a registered atlas only** (see the widget section at the end) — an atlas is a name for a *cell inside a sheet*, and the name→(file, texcoords) table is ClassicAPI's own data. Without it `SetAtlas` can only be a silent no-op that leaves a texture blank, which is worse than the nil method the callers already handle |

`GetHighlightColor` looked like the biggest gap at 39 sites and is not a widget method at all:
every one of them is `DBB2:GetHighlightColor()`, DifficultBulletinBoard's own method on its own
table. Counting call sites without checking the receiver is how that kind of row gets written.

## 2026-11-06: the 34 problems in the script log were 34 addon packaging bugs

A play session reported "a bunch of script errors … including 7 addon load failures", with a
screenshot of `/errors` reading **34 problems**, every visible row `BetterCharacterPanel/…`. The
window holds what the session recorded, so the first job was to read all 34 rather than the
thirteen the list shows. A capture over the player's own AddOns folder with an eval that walks
`BenillaGetScriptErrorInfo` printed every row:

```sh
BENILLA_HOME=$SCRATCH/bhome WOW_CAPTURE=ui-spellbook WOW_CAPTURE_ADDONS=1 \
  WOW_CAPTURE_SAVED=C_Thun-Gromgosh WOW_CVAR=checkAddonVersion=0 \
  WOW_CAPTURE_EVAL=$SCRATCH/dump_errors.lua WOW_CAPTURE_OUT=/tmp/shot.png \
  cargo run -q --release -p benilla
```

41 rows offline (the extra seven are the no-server artifacts a capture always adds: `UnitFactionGroup`
nil in HCQuest, `GetXPExhaustion` nil in `ExhaustionTick`, a nil concat in TurtleMail, and the
combat-stats stand-in). **Not one of the 34 was a benilla defect.** The breakdown:

| rows | cause | verdict |
| --- | --- | --- |
| 16 | `BCP_Inspect` parents to `InspectPaperDollFrame` and anchors 45 overlays to `Inspect*Slot` | `Blizzard_InspectUI` is `## LoadOnDemand: 1`, so none of those frames exists when BetterCharacterPanel loads. Faithful: the log line even says so (`is LoadOnDemand — not loaded`) |
| 7 | `.toc`/`<Script file>` lines naming files the package does not ship | BigWigs names `Raids\Other\Nerubian.lua` (only `NerubianOverseer.lua` exists); QuickHeal names `libs\AceDB-2.0\` and four `ItemBonusLib-1.0\Locales\` files it has neither of; Gromissingcrafts' `LibCraftingProfessions-1.0.xml` asks for a `LibStub.lua` that sits one directory up |
| 10 | `inherits=` / `parent=` / `relativeTo=` on TitanPanel, InfoBar and Outfitter frames | optional-dependency integrations in FishingBuddy, QuickHeal and WIM for addons this player does not have. `QuickHealMeleeDPSListEntryTemplate` is never defined anywhere in QuickHeal — an upstream bug, 10 inherits deep |
| 4 | `unknown CVar '…' (not host-registered)` | `worldMapShowPlayerCoords`, `worldMapShowCursorCoords`, `mapFade` (OpenMapClassic switching off three map features 1.12 has not got — see `cvars::tests::the_three_retail_world_map_cvars_stay_unregistered_and_the_write_is_refused`) and `InputDeviceInterfaceStyle` (SoftSpoken probing for the retail gamepad UI) |

### What the reference shows the player for each of these: nothing

The reference logs a missing parent, a missing `relativeTo` and an unknown `inherits` at severity 2
into `FrameXML.log`, and answers `SetCVar` on an unregistered name by **raising**
`Couldn't find CVar named '%s'` (`0x842310`) — which every addon that writes one catches, because
they write them inside a `pcall` precisely expecting absence. None of it reaches `_ERRORMESSAGE`,
so none of it reaches a screen. Our script log is benilla's own window and was a deliberate
superset, which is right for a compatibility report and wrong for the line that says
**"34 problems"**: a TitanPanel plugin with no TitanPanel is not a problem with this client.

So the three kinds now split two ways in `ScriptLogFrame.xml`. `error` (code raised) and `load`
(an addon is not running) are **problems** and are listed. `warn` — "a call was accepted and did
not do what it said" — is a **note**, counted beside the problems in the summary and listed only
when the new **Show notes** checkbox is ticked. Nothing is dropped: the log file still carries
every one, collapsed by shape, and the window is one click from all of them.

### The seven load failures, fixed where they live

Each of the seven is a line in a third-party package naming a file that package does not contain,
so each is fixed in the player's own copy and mirrored to `Addon_Ports/`:

- `bigwigs_port` — `Raids\Other\Nerubian.lua` commented out of the `.toc`.
- `quickheal_port` — the `AceDB-2.0` line and the four `ItemBonusLib-1.0\Locales\` lines commented
  out of the `.toc`. Nothing in QuickHeal references AceDB.
- `gromissingcrafts_port` — `<Script file="LibStub.lua">` → `<Script file="..\LibStub\LibStub.lua">`.
  A `<Script file>` resolves against its own document's directory, which is the rule the reference
  uses too; without it *every handler in that file is missing* and the addon then raised twice at
  load (`LibCraftingProfessionsConstants` nil, `LibCraftingProfessions` nil). Both raises are gone.
  Note XML forbids `--` inside a comment, and our parser says so: a first attempt at this edit
  failed with `malformed FrameXML document: comment at 2:5 contains '--'`.

### BetterCharacterPanel's inspect half never ran, on any 1.12 client

`BetterCharacterPanel.xml` builds `BCP_Inspect` under `InspectPaperDollFrame` and anchors 45
enchant overlays to the fifteen `Inspect*Slot` buttons, and `-paperdoll.lua` captures
`InspectPaperDollFrame_OnShow` into `_Orig_` at file scope. All of it is `Blizzard_InspectUI`'s,
and that addon is LoadOnDemand, so at BetterCharacterPanel's load time the parent is nil, the 45
anchors miss, `_Orig_` is nil, and the hook the addon installs is overwritten the moment
Blizzard_InspectUI *does* load. The addon cannot declare `## Dependencies: Blizzard_InspectUI`
either — that would disable it, since a LoadOnDemand dependency is never loaded at startup.

`bettercharacterpanel_port` adds three lines at the top of `BetterCharacterPanel-lib.lua`, which
the `.toc` runs before `-paperdoll.lua` and before the `.xml`:

```lua
if not IsAddOnLoaded("Blizzard_InspectUI") then
    pcall(LoadAddOn, "Blizzard_InspectUI")
end
```

All 16 rows go, and the inspect panel's enchant overlays start working for the first time.

### The stats column could not be scrolled to its bottom

Same session, same panel: the right-hand stat cards stopped mid-`Defenses vs Boss` at the bottom of
the bar's travel. Measured on the live panel:

| | |
| --- | --- |
| `BCPPFUIStatsScrollFrame:GetHeight()` | 359 |
| `BCPPFUIStatsContent:GetHeight()` | 699 |
| `BCPPFUIStatsScrollBar` max | 340 |
| `BCPPFUIStatsScrollFrame:GetVerticalScrollRange()` | 388 |

The bar's maximum is derived from the content height two lines after it is set, so 699 *is* the
limit — and the content is not 699 tall. `BCP_BuildScrollContent` ends its eight-card loop with
`yOffset = 744` and then declares `contentFrame:SetHeight(yOffset - 45)`. The last card's bottom is
at 741 (`yOffset` minus the 3-unit gap the loop adds after every card, the last one included), so
the declared height was 42 short and the bar stopped 42 short of the end. The engine's own 388 is
not the deviation it looks like: `scroll_range` unions the child's whole subtree
(`subtree_span`, the reference's `0x786f80`), and the pfUI card backdrops hang ~6 units past the
content frame.

`yOffset - 45` → `math.max(0, yOffset - 3)`. Content 741, bar max 382, and at full travel the last
card's bottom lands on the window's bottom.

### OctoPawn's OP Score was printed inside the title dropdown

`OctoPawn/UI/Paperdoll/Paperdoll.lua` seats its score frame at `TOP, PaperDollFrame, TOP, 0, -57` —
stock 1.12's free row under the name and level. This realm puts `PaperDollFrameTitlesDropdown`
there, and pfUI-turtle's Character skin re-seats it under the guild line, so the score landed in
the middle of the title box.

Measured off the player's own screenshot rather than a capture, because a capture has no titles and
the dropdown is hidden there: the pfUI backdrop's top and bottom border rows are the only two rows
in that band where all 321 sampled pixels are bright, at y=152..154 and y=181..183, giving a 31 px
box for a 25-unit backdrop — 1.24 px/unit, which the 12 px tall 9.69-unit level FontString confirms.
The ink of the level line ends at y=123, so the free gap is 29 px = **23 units**, against the 11
units one line of `GameFontNormalSmall` needs.

The anchor is now `TOP, CharacterLevelText, BOTTOM, 0, -3` with the holder at 11 units, taken off
the level text rather than off the dropdown: the dropdown's own top moves with the guild line,
present or not, and this gap does not. A capture cannot check it, and reads only 4.7 units of gap,
because with no server there is no title, `CharacterGuildText` collapses to a 1-unit box and the
dropdown rides up with it — but anchoring to the level text is the safe side of that
disagreement, since it clears the level line in *both* layouts where anchoring to the dropdown
would only clear it in one.

**A rect is in its own frame's scale.** `PaperDollFrameTitlesDropdown:GetEffectiveScale()` is 0.9,
so its `GetBottom()` of 747.8 is 673.0 in the UIParent units every other frame here reports, and
comparing the two raw looked for a while like the window drawing 75 units from where it said it
was. It is not: guild bottom 703.65 minus the skin's `-2` *in the dropdown's own units* (1.8
screen units) is 701.85, which is exactly `779.83 × 0.9`. Our resolver crosses the scale boundary
correctly; the probe did not.

### The `SetOwner: unknown anchor 'BOTTOMRIGHT'` hunt is over

A long-standing diagnostic (`tooltip::verbs`) existed because a real session emits 283 of
`SetOwner: unknown anchor 'BOTTOMRIGHT' on owner 'WorldFrame'` and three static sweeps of every
installed addon failed to find the caller. It printed its own call site this session, and the
caller is not an addon at all — it is the realm's own FrameXML:
`Shop_ProcessEntries` (`Interface\FrameXML\Turtle_ShopUI\Turtle_ShopUI.lua:530`) runs
`ShopFrameScanTooltip:SetOwner(WorldFrame, "BOTTOMRIGHT")` once per shop entry before
`SetHyperlink`, to force each item into the cache. The tooltip is a hidden scanner that is never
positioned for anyone to read, so the reference's own fallback to mode 0 / `ANCHOR_LEFT` is all
that code ever got from it either. A true report of sloppy realm code, not a gap here.

## `NORMAL_FONT_COLOR:GetRGB()` — the `/who` list, and a global 1.12 never had

`ui_script/manifest.rs`'s `install_font_colour_objects`, beside the other load-time repairs.

1.12 ships its font colours as loose `{ r, g, b }` tables (`Fonts.xml`); every client from Legion
on makes them `ColorMixin` objects, and addon code written in that dialect calls methods on them
rather than reading the fields. pfUI does, in both directions at once:

| call | where | what it did here |
| --- | --- | --- |
| `NORMAL_FONT_COLOR:GetRGB()` | `modules/socialmod.lua:145`, `modules/loot.lua` ×5 | **26 raises in one of grom's sessions**, every one from opening the Who tab. The list drew uncoloured and each row cost a traceback; the master-loot menu has the same five lines waiting for a raid |
| `WHITE_FONT_COLOR:GetRGB()` / `:GetRGBA()` | `modules/totems.lua:22-23`, `modules/minimap.lua:198` | indexes a nil: 1.12 has no such global at all |

The six `*_FONT_COLOR` tables 1.12 declares (`reference/1.12-globals.tsv`) get `ColorMixin` as a
**metatable**, not a `Mixin` copy. Upstream copies the methods in as fields, which is right for an
object it owns; these tables are FrameXML's, FrameXML reads them, and a 1.12 addon is free to walk
one with `pairs`. `__index` leaves `pairs(NORMAL_FONT_COLOR)` answering exactly the keys it answers
on the reference while the methods still resolve. `a` is the one field added, because `GetRGBA` has
to answer something and modern WoW's own `NORMAL_FONT_COLOR` is opaque. A table that already
carries a metatable is left exactly as found. `WHITE_FONT_COLOR` is created only if absent.

It lives in `manifest.rs` rather than beside `ColorMixin` in `compat/classic_api/color_mixin.rs`
for the same mechanical reason as `/focus`: the tables do not exist until `Fonts.xml` has run, and
the compat layer installs before FrameXML loads. Named one by one rather than swept out of `_G`,
so an addon's own table of the same name never gets a metatable it did not ask for.

## `MasterSoundEffects`: whose sound a cut may stop

`script/sound.rs`'s `SoundRequest::CutEffects`, spent by `sound/kit.rs`'s `stopped_by_reenable`.
**A deviation, and a deliberate one.**

`SetCVar("MasterSoundEffects", 0)` then `..., 1)` is the only way a 1.12 addon can stop a sound
that is already playing, and the reference's stop is indiscriminate: `0x7a67a0` walks the live
instance list and stops every node in it, whoever started them. That is fine while one addon at a
time uses the toggle, and this install has two that use it for opposite ends:

* **SoftSpoken** spends it to stop *its own* clip before replaying it, and to duck the game's own
  NPC bark while it reads.
* **unitscan** spends it to make sure of a channel for its alert — `unitscan.lua:55-59` is the
  pair, then `PlaySoundFile`. It is not aimed at anybody.

With the reference's rule, unitscan's horn cuts whatever SoftSpoken is in the middle of reading.
grom, 2026-11-08: *"unitscan sound will interupt softspoken reading something, this is really
annoying, I still want the unitscan sound but for softspoken to not be silenced."*

Nothing in the toggle separates the two uses, so the **caller** does. `PlaySoundFile` and the
toggle each carry the addon whose file made the call (`script/mod.rs`'s `calling_addon`, attribution
by chunk name: an addon's files load as `@Interface\AddOns\<Name>\<file>`). A cut still stops every
kit-played bark — that is the game's own audio, which is what an addon ducking "the sound" means by
it — and among `PlaySoundFile` audio it stops only the calling addon's own. Both of SoftSpoken's
uses survive intact: stopping its own clip is cutter == owner, and ducking NPC dialogue is a kit.

## An item template nobody answered

`items.rs`'s `retry_unanswered_templates`, over `query_cache.rs`'s `sweep_pending`.

The ask-once rule is the reference's `DBCache` and it is right for everything it covers: one query
per entry per connection, a negative cached as a negative. What it has no arm for is a query that
goes out and is **never answered**, and the whole cost of that falls on the player —
`GetItemInfo` keeps returning nil, so the item draws with no name, no icon and no tooltip, in the
bag, in the quest frame's required-items box and in every addon that reads it, for the rest of the
session, and nothing ever asks again.

grom, 2026-11-08: *"on the quest Deeprun Rat Roundup, I'm not recieving the flute item needed for
the quest"*. He had it the whole time. Entry **17117**, Rat Catcher's Flute, bag 0 slot 2 — the
only trace of it in a three-hour log is `GetNumJunkItems` reporting one carried slot *"with no
item template yet"*, twice.

An unanswered ask is now re-sent after 5 s, three sends in all, and then reported once. Bounded on
purpose: an entry the server genuinely does not know is answered with the high-bit miss and never
reaches the sweep, so a key that survives three sends is one nothing is going to answer. The same
gap exists for creature names and gameobject templates and is left alone until one of them is seen
to drop an answer, since a nameless mob is at least self-correcting on the next
`SMSG_UPDATE_OBJECT`.

## The map tooltip that read as invisible — 73% opaque art, not a draw order

Not a client change: `OpenMapClassic/Map/Extras.lua` (the port), `BackTooltip`.

grom sent two screenshots of a pfQuest quest-node tooltip he could not read on the world map, and
it looks exactly like a strata fault — so that is what was measured first, and it is not one.
`WorldMapTooltip` reports `strata=TOOLTIP lvl=1`, the stitched art is `FULLSCREEN` at levels 3..190,
`ZKey` puts the stratum in its top four bits, alphas are 1.0 on both sides, and the frame trees of
`WorldMapTooltip` and `ItemRefTooltip` are identical down to pfUI's backdrop child.

Four panels over the same stitched map settled it: `WorldMapTooltip` and a **fresh frame with a
stock backdrop** both read through; the same frame with a flat `ARTWORK` texture instead of a
backdrop is solid, on `WorldMapFrame` and on `UIParent` alike. So it is the backdrop art, and
decoding it says so outright — every texel of `Interface\Tooltips\UI-Tooltip-Background.blp` is
RGBA(142, 140, 142, **187**), 73% opaque.

Which is faithful. On Blizzard's muted parchment zone map the quarter that comes through is
invisible; on OpenMap's bright, busy stitched map it is all you see. `GameTooltip` does not have
the problem because pfUI puts a solid panel behind it, and nothing skins `WorldMapTooltip`. The
port now does the same: one opaque texture on the tooltip's `BACKGROUND` layer, inset past the
border so it still looks like a tooltip, shown only while the stitched map is what is underneath.

### 2026-11-08: one sentence above is wrong, and the bare map's answer is different

**pfUI does skin `WorldMapTooltip`.** `skins/blizzard/tooltips.lua:10` hooks its `OnShow` and
calls `CreateBackdrop`/`CreateBackdropShadow` there — not in the loop over `GameTooltip`,
`ItemRefTooltip` and the two shopping tooltips three lines above it, which is what a grep for the
frame name at load time finds. Measured with grom's own saved config: `WorldMapTooltip.backdrop`
exists at `TOOLTIP lvl 0`, and because his `appearance.border.force_blizz` is `"1"` there is a
second child, `.backdrop_border`, at `lvl 3`. So the 73%-opaque art is behind a solid pfUI panel
and was never what he was looking through. The OpenMap backing above is harmless and moot —
OpenMap is retired; he is on the bare map now.

On the bare map the tooltip renders correctly and solidly. What is wrong with it is its **size**:

| `appearance.worldmap.tooltipsize` | `WorldMapTooltip:GetScale()` | effective |
| --- | --- | --- |
| `"0"` — pfUI's own default, labelled *World Map Scale* | 1.000 | **0.700** |
| `"1"` — 100% | 1.429 | 1.000 |

`WorldMapTooltip` is a child of `WorldMapFrame`, and pfUI scales that frame to `0.70`
(`C.position["WorldMapFrame"].scale`, `modules/map.lua`). `UpdateTooltipScale` exists to undo
that — `WorldMapTooltip:SetScale(tooltipscale/scale)` — but only when `tooltipsize > 0`; the
shipped default `"0"` means *inherit*, so every tooltip on the world map, pfQuest's included,
draws at 70% while every other tooltip in the game draws at 100%. It is a pfUI setting, not ours:
`/pfui` → Appearance → Map → **Map Tooltip Scale**.

Also on that map, and the same report: **SoftSpoken Places paints its own tooltip at the cursor.**
`SoftSpoken_Places/UI/MapHover.lua` creates `SSZMapLoreTooltip` (`GameTooltipTemplate`,
`ANCHOR_CURSOR`, repainted at 11 Hz) whenever the pointer is over a subzone it has lore for, and
ends it with "Click to read its story". Sweeping 247 points across Dun Morogh it resolved on the
**first** one, which is the measured form of grom's "the area is very large". Upstream ties it to
`showMapPanel`, the same saved flag as the lore panel and the click, so there is no way to be rid
of the box without giving up the panel — and the checkbox that writes it reads *Show Map Lore
Panel*, which is why nobody finds it. `Addon_Ports/softspoken_port/` splits it onto its own
`mapHover` setting, default off, with its own checkbox.

### 2026-11-09: and the dropdowns above it were under the art

Same map, same chain, the other half of grom's report: *"the map is not properly sized in the
window and I can't see/click the dropdowns at the top"*. What he could see was two small circles
and a search box poking out above the parchment — the bottom edge of pfUI's title bar, with
everything below it buried.

The chain of facts, all measured on his saved variables rather than inferred:

| | |
| --- | --- |
| `benilla-config/saved-variables.lua:51` | `WORLDMAP_WINDOWED = 1` |
| `WorldMapFrame.lua:40` | at `VARIABLES_LOADED`, that calls `WorldMapFrame_Minimize()` |
| `WorldMapFrame.lua:201-203` | which pins `WorldMapPositioningGuide` to the **window's own two corners** (`+0,+1` / `+1,+0`), not its declared 1024x768 |
| `WorldMapFrame.xml:261` | and both dropdowns are anchored `TOP, -80, -35` to that guide, so they land 34 to 66 below the window's top |
| `WorldMapFrame.lua:225-228` | which is why the same function then sets their alpha to 0 and takes the mouse off them |
| `pfUI/modules/map.lua:111` | pfUI resizes the window to `WorldMapButton` + 15x55 of chrome — 1017x723 |
| `pfUI/modules/map.lua:154` | and `SkinDropDown` runs over both, which puts them back at alpha 1 |

So they return at full alpha into a band whose geometry the realm never meant to be seen, and
`WorldMapDetailFrame` draws over them: level 3 against their level 1. Measured: **31 of their 32
points under the art**, a click on the sliver reaching the map. pfUI's own 55 points of chrome is
11 short of the 66 its dropdowns' anchor asks for, so even without us the band does not fit.

What is ours is that our canvas fills the window an addon sized instead of leaving the art a
701x468 patch in the corner of it, which is what makes the burial total rather than partial. The
fix is in `MapCanvas.lua`'s `WindowedInset`: when the dropdowns are shown with a non-zero alpha,
the windowed top inset becomes their bottom plus four, so the art starts underneath them. When
they are hidden — stock, and every chain with no map addon — it stays 1.12's own 33 and the
windowed map is pixel-identical to what it was. Pinned by
`a_visible_map_dropdown_gets_the_windowed_art_out_from_under_it`.

The cost is height: the art is 633 points tall in that window instead of 668, so the fit-to-window
zoom lands at 0.95 and the sheet is pillarboxed by about 17 points a side. That is the trade for a
usable continent and zone picker, and it is what pfUI's layout was asking for all along.

Worth writing down separately: **a map capture is a different map without
`benilla-config/saved-variables.lua` in the capture home.** `WORLDMAP_WINDOWED` lives there, and
without it every capture opens the maximized map. Three earlier runs could not reproduce this
report for that reason, and reproducing it by calling `WorldMapFrame_Minimize()` by hand produced
a *different* state again — minimize after pfUI's pass, rather than before it, which is what
leaves the dropdowns at alpha 0 instead of 1. `local_state.rs`'s own comment says so; the farm
simply did not have the file.

## ClassicAPI's VM half: the stdlib it backports and the error-report surface

The bar for this directory moved from "what the installed addons call" to "what the DLL
provides", so the VM half was re-measured against ClassicAPI v1.20.2's own source and closed.

| piece | where | what it is |
|---|---|---|
| the rest of the 5.1 stdlib | `compat/classic_api/stdlib_backport.rs` | `table.maxn`, `math.sinh/cosh/tanh`, `newproxy`, the whole `coroutine` library, bare `strmatch`/`gmatch`/`strrev`, `collectgarbage`'s 5.1 words |
| `xpcall(f, handler, ...)` | `third_party/lua-src` `lbaselib.c` | the arguments past the handler reach `f`; stock 5.1 drops them |
| `gsub` with a function | `third_party/lua-src` `lstrlib.c` | a replacement function answering a non-string **drops** the match (the client's 5.0 rule), while a replacement table keeps 5.1's rule |
| `debugstack(thread, …)` | `script/stdlib.rs` | a coroutine as first argument, and a call made inside a coroutine reads that coroutine |
| `GetCallstackHeight`, `GetErrorCallstackHeight`, `SetErrorCallstackHeight`, `debuglocals` | `compat/classic_api/debug_ext.rs` | real, over three read-only stack probes added to the Lua fork and kept in the registry |
| `scrub`, `difftime`, `CallErrorHandler`, `assertsafe` | same | |

The part that changed behaviour for every addon: **the error handler now runs at the raise**.
A frame script that raised used to be reported after the frame, when the failing stack was
gone, so a handler like BugSack's `debugstack(3)` + `debuglocals(3)` could only describe the
dispatcher. The handler `seterrorhandler` installed is now called from the `xpcall` message
handler while the failing frames are still live, with the error height set so
`GetCallstackHeight() - (GetErrorCallstackHeight() - 1)` lands on the raising function, and it
hears the bare message as 1.12's does. An error with no live stack (a file that fails to load,
a host-side error) still goes through the deferred queue; one delivered at the raise is not
delivered twice.

Lua-made coroutines are bound by the same runaway-script limit as the main thread: the limit is
a *global* hook, because a per-thread hook does not follow `coroutine.create`.

## ClassicAPI items, containers, equipment sets: brought to the DLL's shapes

Re-measured against v1.20.2's spec, function by function, and fixed where ours differed.

| area | what changed |
|---|---|
| `C_Item` | every getter takes an id, a name, a link, an `ItemLocation` or an item guid; `{equipmentSlotIndex=N}` reads slot N (it read N-1); `GetItemInfo` answers the spec's 18 values; `RequestLoadItemData(ByID)` fires `ITEM_DATA_LOAD_RESULT`; `Item:CreateFrom{ItemLocation,BagAndSlot,EquipmentSlot,ItemGUID}`; item guids are carried from the feed |
| `C_Container` | `GetContainerItemInfo`'s field set and its `buf` argument, free-slot and durability shapes, `GetItemCooldown` by link |
| currency | `GetCoinTextureString` (answered nil for every input), `GetCoinText`, `Constants.MoneyFormattingConstants` |
| paper doll | `C_PaperDollInfo.*`, `GetAverageItemLevel`, `GetCritChance`, `GetRangedCritChance` |
| `C_EquipmentSet` | real: sets are held per character in `benilla-config/equipment-sets/<realm>-<character>.txt`, and equipping one queues the same bag-to-doll moves a drag does, so the server's refusals and the soulbind prompt apply unchanged |
| loot / merchant / auction | `GetBuybackItemLink`, `GetAuctionSellItemID`, `C_AuctionHouse.CanCancelAuction`, the two read-only `C_Loot` getters |
| Lua half | `ItemUtil` (17 members), the bare `IsConsumableItem`/`IsEquippableItem`/`IsUsableItem`/`IsEquippedItemType`/`CanDualWield`/`IsDualWielding`, `C_Item.ItemHasRange`/`IsItemInRange`/`PickupItem`, `Enum.BagIndex` |

Left out on purpose, because they automate a send the stock UI never makes and this is a
hardcore build: `C_AuctionHouse.PostItem`, `C_Loot.LootUnit`/`LootUnitItem`/`ScanNearbyLoot`/
`LootAllCorpses`, item `UseAtCursor`/`UseAtUnit`, and a real `SortBags` (installed as a no-op).

Left out for want of data: `GetItemStats`/`GetItemStatDelta`, `GetItemClassInfo`/
`GetItemSubClassInfo`, `C_Item.GetEnchantInfo` (each needs a DBC read the UI side has no route
to yet), `IsCurrentItem`, `GetSpellBonusHealing`,
`PickupEquipmentSet`, the item lock writers, the bag portrait setters.

## ClassicAPI spells, spellbook, talents, professions, totems: brought to the DLL's shapes

Measured against v1.20.2's spec, function by function. The spell functions share one identifier
grammar (`classic_api/spell_data.rs`): a spell id, a `spell:` link, a numeric string, or a name
out of the player's or the pet's book, matched whole and case-insensitively with an optional
`(Rank N)`. An identifier that resolves to nothing answers nil or false, never a raise.

| area | what is there |
|---|---|
| `C_Spell` | every member takes a spell identifier; `GetSpellInfo` answers the spec's table, `GetSpellCooldown`/`GetSpellPowerCost` their tables (a rage cost is the DBC's tenths divided out), `GetSpellDescription` with the tooltip's own token substitution, `GetSpellRadius`, `GetSchoolString`, `ResetsMeleeSwing`, `IsSpellPassive`, `GetSpellDispelType` (0 for none). `IsSpellHarmful`/`IsSpellHelpful` read the effects' implicit targets, as the DLL does and its own document does not say: `AttributesEx` bit 7 is clear on Fireball and Polymorph in real data, so a spell may be both or neither |
| bare spell globals | `GetSpellInfo` and its siblings keep 1.12's `(slot, bookType)` overload beside the identifier forms: a number with a string second argument is a book slot. The book type is `"pet"` in any case or `Enum.SpellBookSpellBank.Pet` |
| casting | `CastSpellByID`, `CastSpellNoToggle`, `CastAtUnit`, `CastAtCursor`, `CancelSpellByName`: each goes through the cast path `CastSpellByName` already uses, with its gates. `CastAtCursor` starts the cast and leaves the reticle to the click |
| `C_SpellBook` | the skill-line getters; `GetSkillLineName` takes a `SkillLine.dbc` id |
| `C_SpellActivationOverlay` | `IsSpellOverlayed` and `SPELL_ACTIVATION_OVERLAY_GLOW_SHOW`/`_HIDE`, driven by the reactive-ability state the action bar's usable check already holds |
| totems | `GetTotemInfo`, `GetTotemTimeLeft`, `GetTotemDuration`, the slot constants and priority tables, `PLAYER_TOTEM_UPDATE`. The slot is read off the summon spell's effect (87–90), so a realm's custom totems count; a totem is noted when the player's own summon lands and leaves when its DBC duration runs out |
| tracking | `GetNumTrackingTypes`, `GetTrackingInfo`, `SetTracking` over the tracking spells in the book |
| talents | `GetTalentSpellID`, `GetTalentIDByIndex` for the player's own class |
| professions | `GetTradeSkillRecipeLink`, `GetTradeSkillDescription`, `GetCraftSpellID`, `GetTrainerServiceItemLink` (a profession trainer's recipe to the item it makes, out of the item cache), `IsTradeSkillLinked`/`IsCraftLinked` |
| cast bars | `UnitCastingDuration`/`UnitChannelDuration` over what `UnitCastingInfo`/`UnitChannelInfo` report |
| loss of control | the namespace and its events with the spec's no-data answers |
| items | `IsHelpfulItem`/`IsHarmfulItem`: the aim of the item's use spell, 1 or nil |
| CVars | `autoStand`, `autoDismount`, `autoUnshift`: registered, default `"0"`, stored and read back |

Left out on purpose: the behaviour behind the three CVars (each would send a stand, dismount or
unshift the player did not ask for; they are stored only), `TargetTotem`, placing a
ground spell under the cursor or at a unit's feet, and `GetTradeSkillListLink`/`GetCraftListLink` (no opcode here asks for or
serves a profession link).

Left out for want of data: `GetCurrentLevelSpells` (the skill-line-ability rows carry no class
or race mask on the UI side), `GetSpellBonusHealing` (vanilla streams no healing field), the
overlay's art events (`SPELL_ACTIVATION_OVERLAY_SHOW`/`_HIDE`), a totem's death or recall before
its duration ends and its creature name, talent ids for a class other than the player's (nil),
haste in a cast time, the per-level and percent terms of a power cost, and loss-of-control
detection itself. `GetTotemDuration` and the two cast-duration functions answer the objects
`C_DurationUtil.CreateDuration` builds.

## ClassicAPI units, targeting, auras, group, player info, class, state: brought to the DLL's shapes

Measured against v1.20.2's spec, function by function. A unit token that names nobody answers
the spec's miss for that function (nil, false or nothing), never a raise.

| area | what is there |
|---|---|
| `C_UnitAuras` | an aura table carries the spec's field set (`applications`, `dispelName`, `isHelpful`/`isHarmful`, `charges`, `timeMod`, the boolean flags as `false` rather than nil, `auraInstanceID`); the positional forms answer one nil on a miss; filters take `HELPFUL`, `HARMFUL`, `CANCELABLE`, `NOT_CANCELABLE`, `RAID`, `PLAYER` and a `!TOKEN` negation of each; `GetAuraSlots` pages with `maxSlots` and a continuation token; `GetAuraDataByAuraInstanceID`, `GetUnitAuras`, `UnitAuraBySlot`. An instance id is minted when an aura is first read and holds while the same spell sits in the same slot |
| targeting | `TargetNearestEnemy`/`Friend`/`PartyMember`/`RaidMember`, `TargetNearest`, `TargetNearestEnemyPlayer`, `TargetNearestFriendPlayer`: each queues on the scan Tab already drives and takes the optional `reverse`. None starts an attack |
| unit reads | `UnitCreatureID`, `UnitCreatureFamilyID`, `UnitIsPet`, `UnitIsOtherPlayersPet`, `UnitIsPossessed`, `UnitOwnerGUID`, `UnitCreatedBySpell`, `UnitStandState`, `UnitHealthMissing`, `UnitPowerMissing`, `UnitInRange`, `UnitDistanceSquared`, `UnitInLineOfSight`, `UnitFacing`, `GetUnitSpeed` (current, run, swim), `UnitTokenFromName`, `UnitSelectionType`/`UnitSelectionColor`, `CanBeRaidTarget`, `UnitIsInMyGuild`. `UnitPowerType` answers `(powerType, powerToken)`. The predicates answer booleans where the spec says boolean and `1`/nil where 1.12 does |
| names | `C_PlayerCache` and `UnitNameFromGUID` over the names the session has seen; `C_PlayerInfo.GUIDIsPlayer`/`Creature`/`Pet`/`GameObject`, `GetName`/`GetClass`/`GetRace`/`GetSex`/`IsConnected` over a `{unit=}` or `{guid=}` location; `C_PlayerInfo.CanUseItem` takes an id, a numeric string or a link |
| class and race | `C_CreatureInfo.GetRaceInfo`/`GetClassInfo`/`GetFactionInfo` answer nil for an argument that names no row; `C_ClassColor.GetClassColor` hands out one object per class that reads the live `RAID_CLASS_COLORS` row, so an addon's recolour shows; `FillLocalizedClassList` |
| group | `InviteUnit`, `UninviteUnit`, `PromoteToLeader` over the by-name verbs 1.12 already has |
| player state | `GetShapeshiftForm`, `GetShapeshiftFormID` (0 in no form), `IsStealthed`, `GetSheathState`, `GetPVPDesired`, `IsPetAttackAction`, `IsAtStableMaster`, `GetMirrorTimerInfo`/`GetMirrorTimerProgress` (kept from the `MIRROR_TIMER_*` events) |

`UnitPosition` stays SuperWoW's `(x, y, z)`. ClassicAPI defines the same name as
`(posY, posX, posZ, mapID)`; the realm's addons that call it are written against SuperWoW.

Left out on purpose: `StartAttack`/`StopAttack`, `InteractUnit` and
`C_PlayerInteractionManager.InteractUnit`, `C_DeathInfo.UseSelfResurrectOption` (each acts on the
world without the click the stock UI waits for, and this is a hardcore build), `SetPVP` (the
wire carries a toggle, not a state, so two calls ahead of the server's answer would flip twice),
`SetUnitCursorTexture`, and the character-order pair, which belongs to the login screen's VM.

Left out for want of data: `C_CreatureInfo.GetCreatureInfoByID` and the creature family and type
tables, all of `C_GameObjectInfo`, `ClosestUnitPosition`/`ClosestGameObjectPosition` (no
entry-indexed creature or object table reaches the UI side), `C_PlayerInfo.UnitPosition` (no map
id on the UI side), `UnitHasIncomingResurrection`, `UnitSpellTargetName`, `GetPVPTimer`/
`IsPVPTimerRunning`, `IsAssistingRitual`, `IsLoggingOut`/`IsPlayerInWorld`,
`TargetDirectionEnemy`/`Friend`/`Finished`, `IsTargetLoose` and the soft-target tokens,
`C_SwingTimer`, and an aura's caster: `sourceUnit` is nil and a `PLAYER` filter matches nothing.
`UnitTokenFromName` searches the tokens the frames are fed (player, pet, target, party, raid and
their targets), not every unit in view; a mirror timer's `spellID` is 0.

## ClassicAPI action bars, macros, bindings, chat, quests, combat log: brought to the DLL's shapes

Measured against v1.20.2's spec, function by function. Nothing here sends a packet of its own:
a macro line, a direct binding and an action-bar verb each end in the request the stock slash
command or button click already makes.

| area | what is there |
|---|---|
| macro language | `SecureCmdOptionParse` and the `[options]` grammar (`@unit`/`target=`, `mod`, `button`, `combat`, `harm`/`help`, `exists`, `dead`, `party`, `raid`, `group`, `stance`/`form`, `stealth`, `mounted`, `swimming`, `indoors`/`outdoors`, `pet`, `equipped`/`worn`, `channeling`, `actionbar`/`bar`, `bonusbar`, `cursor`, `spec`, `known`, `no` prefixes, `/` alternatives); `RunMacroText`, `StopMacro`, `GetRunningMacro`, `GetRunningMacroButton`. The commands: `/cast`, `/spell`, `/use`, `/castrandom`, `/userandom`, `/castsequence` (with `reset=`), `/stopcasting`, `/stopmacro`, `/cancelaura`, `/cancelform`, `/dismount`, `/equip`, `/equipslot`, `/click`, `/changeactionbar`, `/swapactionbar`, `/cleartarget`, the `/target…` family, the `/pet…` family. A macro on a bar button and one typed in chat run through the same runner |
| macro display | `#showtooltip` and `#show`, `SetMacroSpell`, `SetMacroItem`, `GetMacroSpell`, `GetMacroItem`, `GetMacroBody`, `C_Macro.SetMacroDisplay`; a macro's button follows the spell or item its first passing line names, re-read five times a second while a body carries a condition. `GetMacroInfo` and its siblings take a name as well as an index |
| action bar | `C_ActionBar` (`GetSpell`, `FindSpellActionButtons`, `HasSpellActionButtons`, `IsOnBarOrSpecialBar`, `IsMacroActionWithShowTooltip`, `IsStackableAction`, `ShouldShowKeyring`, the range-check registration and `ACTION_RANGE_CHECK_UPDATE`), `GetActionInfo`, `GetActionBarPage`, `HasBonusActionBar`, `IsItemAction`, `IsStackableAction` |
| bindings | `SetBinding` to `SPELL name`, `ITEM name`, `MACRO name` and `CLICK button:mouse`, the four `SetBinding*` wrappers, `GetBindingByKey`, `GetBindingAction(key, checkOverride)`, the override layer (`SetOverrideBinding*`, `ClearOverrideBindings`, priority owners), and two focus rows on the key-binding screen. A direct action acts on the key's release, through the macro runner |
| modified clicks | `IsModifiedClick`, `GetModifiedClick`, `SetModifiedClick`, `GetNumModifiedClickActions`, `GetModifiedClickAction` over one table seeded with the stock pairs |
| pointer | `GetMouseButtonClicked`, `GetMouseButtonName`, `GetMouseFoci`, `GetClickFrame`, `GetCurrentKeyBoardFocus`, `securecallmethod`, `secureexecuterange` |
| chat | `GetCurrentChatEvent`, `GetCurrentChatGUID`, `SendSystemMessage` (a local system line), `IsChatAFK`/`IsChatDND`, `C_AutoComplete` over the friends, guild and group names with the three `autoComplete*` CVars |
| social and quests | `AddOrRemoveFriend`, the `C_FriendList` shapes, `GetNumGossipOptions`/`AvailableQuests`/`ActiveQuests`, `C_QuestLog` readers over the log, `GetQuestLogCompletionText`, `ExpandAllFactionHeaders`/`CollapseAllFactionHeaders`, `GetInstanceInfo`, `IsActiveBattlefieldArena` |
| combat log | `COMBAT_LOG_EVENT_UNFILTERED` and `COMBAT_LOG_EVENT`, `CombatLogGetCurrentEventInfo`, the filter list (`CombatLogAddFilter`, `CombatLogResetFilter`, `CombatLog_Object_IsA`), the kept entries and their cursor, the retention pair with the `combatLogRetentionTime` CVar, and the `COMBATLOG_OBJECT_*`/`COMBATLOG_FILTER_*` constants. Fired from the packets the chat combat log already words: `SWING_DAMAGE`/`SWING_MISSED`, `SPELL_DAMAGE`/`SPELL_MISSED`, `SPELL_PERIODIC_DAMAGE`/`_MISSED`/`_HEAL`/`_ENERGIZE`/`_LEECH`/`_DRAIN`, `SPELL_HEAL`, `SPELL_ENERGIZE`, `DAMAGE_SPLIT`, `DAMAGE_SHIELD`, `SPELL_INSTAKILL`, `PARTY_KILL`, `ENVIRONMENTAL_DAMAGE`. An entry is not held to the chat log's display ranges or its periodic switch |

Left out on purpose: `/startattack`, `/stopattack` and `StartAttack`/`StopAttack` (no stock path
starts an attack without a click on the unit), using an item at a unit or placing a ground spell
from a macro, and a macro `/use` or `/equip` while a merchant or bank window is open or the
repair cursor is up (the bag-click path it rides would sell, deposit or repair the item instead;
the line does nothing there). Direct bindings and modified-click changes last for the session and are not
written to the bindings file. `ActionButtonUseKeyDown` is stored and read back; the bar acts on
the release whatever it holds. `SetBinding` to a command no `Bindings.xml` declares still
answers nil. A `SecureHandler`'s binding methods stay no-ops.

Left out for want of data: the combat-log subevents with no decoded packet or no packet field
behind them (`SPELL_CAST_*`, `SPELL_AURA_*`, `UNIT_DIED`/`UNIT_DESTROYED`, `SPELL_SUMMON`,
`SPELL_CREATE`, `SPELL_INTERRUPT`, `SPELL_DISPEL`/`_FAILED`, `SPELL_EXTRA_ATTACKS`,
`DAMAGE_SHIELD_MISSED`, `RANGE_*`: a ranged shot reads `SPELL_*`), a damage shield's spell
(`spellId` 0, `spellName` nil), a caster for `SPELL_INSTAKILL`, and overkill and overhealing
(always 0). Combat-log entries and filters do not survive a UI reload, and the list holds at
most 20,000 entries. Also absent: a chat event's `arg11`/`arg12`, friend notes
(`SetFriendNotes`; `AddOrRemoveFriend` drops its note), `GetLastStandingChange`, the gossip
point-of-interest readers, the completed-quest family (the server's answer is not kept), a
quest probe for a quest outside the log, and `GetInstanceInfo`'s name and map id outside an
instance. `C_AutoComplete` folds case over A–Z only. `GetMouseFoci` answers the one frame under
the pointer.

## ClassicAPI Lua library, CVars, console, secure helpers, client info: brought to the DLL's shapes

Measured against v1.20.2's spec, function by function. Nothing here sends a packet, opens a
file or starts a process.

| area | what is there |
|---|---|
| strings | `strsplit`, `strsplittable`, `strjoin`, `strconcat`, `strreplace`, `strtrim`, `strlenutf8`, `strcmputf8i`, `tostringall`; `string.split`, `string.join` and `string.concat` are the same functions |
| tables | `table.count` (`total, inRange, maxIndex`), `table.wipe`/`wipe`, `table.removemulti`, `tInvert`, the `Mixin` family |
| numbers | `BreakUpLargeNumbers` (under the `breakUpLargeNumbers` CVar), `AbbreviateNumbers`, `AbbreviateLargeNumbers`, `C_StringUtil.GetDefaultAbbreviationBreakpoints` and `CreateNumericRuleFormatter`, `Enum.NumericRuleFormatRounding`, and the separator and unit strings they read |
| encoding | `C_EncodingUtil.EncodeHex` and `DecodeHex` beside the existing members |
| CVars | `C_CVar.SetCVar`, `GetCVarBool`, `GetCVarInfo` (a real `isReadOnly`), `SetTempCVar`/`RemoveTempCVar`, the bitfield pair. `realmList`, `realmName` and `scriptMemory` are read-only to every script writer: `SetCVar`, `C_CVar.SetCVar`, the temp pair and `ConsoleExec` |
| console | `ConsoleAddMessage`, `ConsoleEcho`, `ConsolePrintAllMatchingCommands`, `ConsoleGetAllCommands`, `ConsoleGetColorFromType`, `ConsoleGetFontHeight`, `ConsoleIsActive`, `SetConsoleKey`, `CalculateStringEditDistance`, `Enum.ConsoleCategory`, `Enum.ConsoleCommandType`. There is no console screen: what a script writes to the console goes to the session log |
| secure helpers | `hooksecurefunc` raises its usage line on a wrong shape and refuses the language's own primitives in the global form; `securecall`, `securecallfunction`, `issecure*`, `forceinsecure`, `scrub` as before |
| profiling | `UpdateAddOnMemoryUsage`, `GetAddOnMemoryUsage`, `UpdateAddOnCPUUsage`, `GetAddOnCPUUsage`, `GetFunctionCPUUsage`, `GetFrameCPUUsage`, `GetEventCPUUsage`, `GetScriptCPUUsage`, `ResetCPUUsage`, and the `scriptProfile` CVar. Every time and call count is the profiling-off `0`; the event count is real |
| client info | `GetExpansionLevel`, `GetAccountExpansionLevel`, `GetMaxPlayerLevel`, `ClassicExpansionAtLeast`/`AtMost`, the `LE_EXPANSION_*`, `LE_ITEM_QUALITY_*` and `LE_UNIT_STAT_*` constants, `C_Glue.IsOnGlueScreen`, `Enum.InventoryType`, `Enum.UICursorType`, `FlashClientIcon` (a window-attention request), `C_XMLUtil` over the loader's template registry |
| `ClassicAPI` | every function the layer adds, bound a second time (`ClassicAPI.GetServerTime`, `ClassicAPI.C_Item.IsBound`, `ClassicAPI.string.split`), so it stays reachable after a later file replaces the global |

Left out on purpose: the account and file verbs (`SaveAccount`, `DeleteAccount`,
`GetSavedAccounts`, `LoginWithSavedAccount`, `CopyToClipboard`, `ExportInterfaceFiles`,
`ExportDBCFiles`, `ExportSoundFiles`, `AppendLogToFile`), the launch switches, and anything that
opens a URL or starts a process. `ConsoleExec` does not write a read-only CVar, where the DLL's
`set` does. `CLASSIC_API_VERSION` stays 11800. `GetCVar` and `GetCVarDefault` answer nil for an
unknown name and do not raise; `hooksecurefunc` on a name that holds no function is silent;
`wipe(nil)` is tolerated. The `/classicapi` command, the `_classicapi_*` debug globals and
console tab completion are absent, and the VM keeps its own behaviour where the DLL patches the
interpreter (`getfenv`'s `__environment`, `arg` beside `...`, a nil `table.insert` value).

Left out for want of data: `C_UIColor` (its colour list exists only as the DLL's own embedded
snapshot), `C_APIDocumentation`, per-addon memory and every CPU time (the VM tags no allocation
or call with its addon; the getters answer 0), a console category for a command
(`ConsoleGetAllCommands` files every row under `Default`, and a CVar's help is empty),
`C_Glue.IsFirstLoadThisSession`, the `scriptMemory` row itself (no cap exists to report), and a
template's `sourceLocation` in `C_XMLUtil.GetTemplateInfo`. `<KeyValues>` are reported by
`GetTemplateInfo` as written but not applied to a frame.

## ClassicAPI map, taxi, sound, time, durations, atlases, speech; events, CVars, enums: brought to the DLL's shapes

Measured against v1.20.2's spec, function by function. Nothing here sends a packet, opens a
file or starts a process.

| area | what is there |
|---|---|
| map | `C_Map.GetMapPosFromWorldPos`, `GetUserWaypointPositionForMap`, `GetUserWaypointFromHyperlink`, `MapHasArt`, `GetAreaTriggers` and the box fields of `GetAreaTriggerInfo`; `C_MapExplorationInfo.GetExploredMapTextures` and `GetUnexploredMapTextures`; `USER_WAYPOINT_UPDATED` on a pin placed or cleared. Ids stay Era uiMapIDs, with a zone's `AreaTable` id accepted wherever one is |
| vectors | `Vector2DMixin` with its whole method set, the `Vector2D_*` free functions, `AreVector2DEqual`, `UiMapPoint.CreateFromCoordinates`/`CreateFromVector2D`/`CreateFromVector3D`. Every position a map getter answers is one of these |
| taxi | `C_TaxiMap.GetTaxiPaths` and `GetTaxiPathWaypoints` over `TaxiPath.dbc` and `TaxiPathNode.dbc`; `GetAllTaxiNodes` and `GetTaxiRoute` for the open flight master's window; `reachable`, `mapID` and the world position on every catalog node |
| sound | `C_Sound.PlaySound` and `PlaySoundWithOptions` answer `willPlay, handle`; `StopSound(handle[, fadeMs])`, `C_Sound.IsPlaying`, `SOUNDKIT_FINISHED`, `MuteSoundFile`/`UnmuteSoundFile` (a muted file is skipped by kits, by path plays and by zone music), `C_Sound.GetRecentSoundFiles`, `GetSoundScaledVolume`, `PlayItemSound` (the item's own pickup, drop, use or close sound, for a cached item), `PlayVocalErrorSound`, and the `Enum.ItemSoundType` and `Enum.Vocalerrorsounds` names they take |
| time | `GetServerTime`, `GetTimeCached`, `C_DateAndTime.GetCurrentCalendarTime`, `GetCalendarTimeFromEpoch`, `AdjustTimeByDays`, `AdjustTimeByMinutes`, `CompareCalendarTime`, `GetSecondsUntilDailyReset`; a timer object's `IsCancelled` |
| durations | `C_DurationUtil.CreateDuration` (set from a start, an end or a span; elapsed, remaining and total under each modifier; the three `Format*` printers over a numeric formatter) and `CreateDurationTextBinding`, which keeps a font string showing a running span and writes it only when the text changes. `UnitCastingDuration`, `UnitChannelDuration` and `GetTotemDuration` answer these objects |
| atlases | `C_Texture.RegisterAtlas`, `GetAtlasInfo`, `GetAtlasExists`, `GetAtlasID`, `GetAtlasElementID`, `GetAtlasElements`, and `IsDesaturateSupported`. The registry holds what addons register and nothing else |
| speech | `C_VoiceChat.GetTtsVoices` and `GetRemoteTtsVoices` (both empty), `SpeakText` (validates, then answers `VOICE_CHAT_TTS_PLAYBACK_FAILED` with `"EngineAllocationFailed"`), `StopSpeakingText`, and `C_TTSSettings` over the `ttsVoice`, `ttsSpeed` and `ttsVolume` CVars |
| animation | `SetMaxAnimFramerate`/`GetMaxAnimFramerate`: how often an animation group steps |
| events | `BAG_UPDATE_DELAYED`, `PLAYER_EQUIPMENT_CHANGED` (slot, `1` or nil), `WEAPON_SLOT_CHANGED`, `UPDATE_INVENTORY_DURABILITY`, `UPDATE_SHAPESHIFT_FORM`, `UNIT_TARGET` for the player, `UNIT_POWER_UPDATE`/`UNIT_POWER_FREQUENT`/`UNIT_MAXPOWER` beside 1.12's per-resource events, `MAP_EXPLORATION_UPDATED`, `UI_SCALE_CHANGED`, `MODIFIER_STATE_CHANGED` per physical key |
| CVars | stored only, each saying so in its row: `sortBagsRightToLeft`, `backpackAutosortDisabled`, `bankAutosortDisabled`, `dontShowEquipmentSetsOnItems`, `stopAutoAttackOnTargetChange`, the thirteen `SoftTarget*` targeting dials, `ttsVoice`, `ttsSpeed`, `ttsVolume` |
| enums | `Enum.Base64Variant`, `CompressionMethod`, `DurationTextBindingProperty`, `DurationTimeModifier`, `FlightPathFaction`, `FlightPathState`, `InputContext`, `ItemSoundType`, `ItemTryOnReason`, `StatusBarFillStyle`, `StatusBarInterpolation`, `StatusBarTimerDirection`, `Vocalerrorsounds`; the `LE_SCRIPT_BINDING_TYPE_*` and `SCROLLING_MESSAGE_FRAME_INSERT_MODE_*` globals |

Left out on purpose: the CVars that would claim to steer something drawn with no options-panel
control behind them (`nameplateSelectedAlpha`, `nameplateNotSelectedAlpha`, `ShakeStrengthUI`,
`expandedCursors`, the four `SoftTargetIcon*` rows,
`SoftTargetLowPriorityIcons`, `SoftTargetNameplateSize`). A speech engine: no process is
started for one, so every utterance fails by event and `VOICE_CHAT_TTS_VOICES_UPDATE` never
fires. Built-in atlas names, the raid markers among them: no name is registered, so
`Texture:SetAtlas` draws only an atlas a script registered itself. A duration object is a locked table and not
userdata, and has no `Evaluate*`, `SetClock` or colour-curve members. `C_Sound.PlaySound`
answers `willPlay` from what the VM knows (the kit exists, nothing is muted); a mixer refusal
reads as a handle that finishes on the next frame. `"Master"` is the master volume alone. The
realm's FrameXML replaces the global `GetServerTime`; `ClassicAPI.GetServerTime` keeps the epoch
one. `UNIT_TARGET` is announced for the player only, the power events for a unit's displayed
power only, `UPDATE_MOUSEOVER_UNIT` still fires on gain only, and `PLAYER_ENTERING_WORLD` and
the chat events keep 1.12's arguments.

Left out for want of data: `C_MapExplorationInfo.GetExploredAreaIDsAtPosition` (the overlay
art's alpha at a texel, which the VM does not hold), `SetPortraitTextureFromCreatureDisplayID`
(the portrait bake is keyed on a unit), `SetUnitCursorTexture`, a node's `isUndiscovered` (the
known mask arrives only with a flight master's window), and the 58 events with no state
change behind them here: `ACTION_USABLE_CHANGED`, the auction multisell trio,
`CREATURE_DATA_LOAD_RESULT`, `GAMEOBJECT_DATA_LOAD_RESULT`, `GET_ITEM_INFO_RECEIVED`,
`CURSOR_CHANGED`, the global mouse pair, `DYNAMIC_GOSSIP_POI_UPDATED`,
`FACTION_STANDING_CHANGED`, `HEARTHSTONE_BOUND`, `INCOMING_RESURRECT_CHANGED`,
`SELF_RES_SPELL_CHANGED`, `LEARNED_SPELL_IN_SKILL_LINE`, the three loot-history events,
`LOOT_SCAN_COMPLETED`, the loss-of-control pair, `PLAYER_MOUNT_DISPLAY_CHANGED`, the
soft-target trio, the started/stopped moving, turning and looking pairs, `PLAYER_SWING` and its
range update, `PVP_TIMER_UPDATE`, `QUEST_ACCEPTED`, `QUEST_REMOVED`, `QUEST_QUERY_COMPLETE`,
`SPELL_ACTIVATION_OVERLAY_SHOW`/`_HIDE`, `UNIT_AREA_CHANGED`, `UNIT_AURA_DELTA`,
`UNIT_CONNECTION`, `UNIT_DISTANCE_CHECK_UPDATE`, `UNIT_IN_RANGE_UPDATE`, `UNIT_SPELL_HASTE`,
`UNIT_TARGETABLE_CHANGED`, `UNIT_SPELLCAST_SENT`, `_FAILED_QUIET`, the interruptible pair and
the reticle pair, `WEAR_EQUIPMENT_SET`, and the four speech events an engine would fire. A cast
event's `castGUID` stays nil.

## ClassicAPI widgets: frame types, animation, cooldowns, script parts, and the method additions

| area | what answers |
|---|---|
| frame types | `CreateFrame("Cooldown")`, `"EventFrame"`, `"EventButton"`, `"EventScrollFrame"`, `"EventEditBox"`, each composed over the stock type it extends, and `CooldownFrameTemplate`. `CreateFrame`'s fifth argument is the id, and a template list may be separated by spaces as well as commas |
| animation | `CreateAnimationGroup`, `GetAnimationGroups`, `StopAnimating` on frames, textures and font strings. Groups run on a clock: orders in sequence, start and end delays, smoothing, `REPEAT` and `BOUNCE`, `Play([reverse])`, `Pause`, `Stop`, `Finish`, `GetProgress`, `GetLoopState`, `IsPlaying`/`IsPaused`/`IsDone`/`IsPendingFinish`, the framerate limit and its per-group opt-out, and `OnPlay`, `OnUpdate`, `OnLoop`, `OnPause`, `OnStop`, `OnFinished`. An `Alpha` animation fades its target (`SetFromAlpha`/`SetToAlpha` or `SetChange`, `SetToFinalAlpha`, `SetTarget`/`SetTargetName`/`SetChildKey`/`SetTargetKey`/`SetTargetParent`). The clock holds a handler only while a group plays |
| cooldown | `SetCooldown`, `SetCooldownDuration`, `SetCooldownFromExpirationTime`, `GetCooldownTimes`, `GetCooldownDuration`, `GetCooldownDisplayDuration`, `Clear`, `SetPaused`/`Pause`/`Resume`/`IsPaused`, `SetReverse`, `SetHideCountdownNumbers`, `GetCountdownFontString`, `SetCountdownFormatter`, `SetCountdownAbbrevThreshold`, `SetCountdownMillisecondsThreshold`, `SetMinimumCountdownDuration`, the swipe, edge and bling setters with their getters, and `OnCooldownDone`. The shade is a wipe that empties downwards; the numbers follow the `countdownForCooldowns` CVar, registered when the first cooldown is made |
| script parts | `SetScript`, `GetScript` and `HookScript` take a binding type on an intrinsic frame: the precall and postcall parts run around the handler and survive its replacement. The four event types send their scripts as callbacks through `EventFrameMixin` and its siblings |
| scripts | `OnEnable` and `OnDisable` on a button's state edge, `OnMinMaxChanged` on a slider or status bar whose range moved, `Click(button, down)` |
| regions | `ClearPoint`, `AdjustPointsOffset`, `ClearPointsOffset`, `GetPointByName`, `GetScaledRect`, `GetUnscaledWidth`/`Height`/`Size`, `IsRectValid`, `GetBoundsRect`, `IsDragging`, `GetScale` and `GetEffectiveScale` on textures and font strings, and the four protection questions, answered as an unprotected client answers them. `GetPoint` numbers anchors in point order, `TOPLEFT` first, whatever order they were set in |
| mouse | `SetMouseClickEnabled` and `SetMouseMotionEnabled` split `EnableMouse` in the hit test; `IsMouseMotionFocus` |
| frames | `SetParent` carries the frame's children by the levels the frame moved; `DesaturateHierarchy`; `SetStatusBarTexture(texture)` adopts one of the bar's own textures; `SetColorFill`, `SetStatusBarDesaturated` and `SetStatusBarDesaturation` through the fill texture |
| edit box | `Enable`/`Disable`/`IsEnabled`, `SetHighlightColor`/`GetHighlightColor`, `GetCursorPosition`, `GetUTF8CursorPosition`, `ClearHighlightText`, `ClearHistory`, `HasText` |
| font string | `GetNumLines`, `GetLineHeight`, `GetUnboundedStringWidth`, `GetWrappedWidth`, `GetFieldSize`, `SetTextToFit`, `SetFontHeight`/`GetFontHeight` (also on a Font) |
| texture | `SetAtlas`/`GetAtlas` for a registered atlas, `ResetTexCoord`, `SetSpriteSheetCell` |
| message frame | `GetMessageInfo`, `BackFillMessage`, `RemoveMessagesByPredicate`, `SetScrollOffset`/`GetScrollOffset`, `GetMaxScrollRange`, `ScrollByAmount` |
| tooltip | `SetAnchorType` with `ANCHOR_TOP` and `ANCHOR_BOTTOM`, `GetMinimumWidth`, `GetPadding`, `IsUnit`, `SetItemByID`, `SetInventoryItemByID`, `SetTotem`, `SetEquipmentSet` |
| stored only | kept and read back, with nothing drawn or dispatched differently: `SetPropagateMouseClicks`/`Motion`, `SetUsingParentLevel`, `SetDontSavePosition`, `SetAlphaGradient`, `SetClampRectInsets`, `SetMotionScriptsWhileDisabled`, `SetCountInvisibleLetters`, `SetMaxLines`, `SetReverseFill`, `SetFillStyle`, `SetRotatesTexture`, `SetVertexOffset`, the mask list, the model flags (`SetDoBlend`, `SetKeepModelOnHide`, `SetAutoDress`, `SetSheathed`, `SetGlow`), a cooldown's edge, bling, rotation and textures, a group's `SetInitialOffset`, and the numbers of a `Translation`, `Scale`, `Rotation` or `Path` animation, which keep their timing and scripts and move nothing |

Left out on purpose: `Enable`, `Disable` and `IsEnabled` on a Slider (`script/tests/slider.rs`
records the conflict with 1.12's slider). The mouse-half XML attributes are not read by the
loader. A radial cooldown sweep, its edge and its end flash:
the paint pass draws axis-aligned quads, so the shade is a vertical wipe and the other two are
flags. Movement, scaling and turning by animation, for the same reason. `RegisterForMouse`,
`SetFrameStack`, `GetSourceLocation`. The default-text helpers of
`EventEditBoxMixin`; and its `OnCursorChanged` callback carries `x, y, width` without the
height, since a callback registry forwards four values. `GetCountdownFormatter` answers the
formatter that was set and not a copy. `OnCooldownDone` is a script name every frame type
accepts. No atlas name is built in, so `SetAtlas` draws only what a script registered.

Left out for want of data: a font string's `SetRotation` (text is not turned); `GetGlyphVerts`, `GetCorners`; a status bar's
interpolated value and timer (`SetTimerDuration`, `GetTimerDuration`, `GetInterpolatedValue`,
`IsInterpolating`, `SetToTargetValue`); a message frame's insert mode and its display-refresh
callback; the tooltip's `SetItemByGUID`, `AddSpellByID`, `SetTalentByID` and `AddTexture`; and
the model verbs that name a display or an animation (`SetDisplayInfo`, `SetCreature`, `SetItem`,
`SetAnimation`, `FreezeAnimation`, `HasAnimation`, `SetPortraitZoom`, `SetCamDistanceScale`,
`RefreshCamera`, `CanSetUnit`, `GetDisplayInfo`, `ApplySpellVisualKit`, `UndressSlot`,
`IsGeoReady`).

## nampower: brought to the DLL's shapes (4.6.1 source)

| area | what answers |
|---|---|
| spell verbs by name | every stock verb that takes a book slot (`GetSpellTexture`, `GetSpellName`, `GetSpellCooldown`, `GetSpellAutocast`, `ToggleSpellAutocast`, `PickupSpell`, `CastSpell`, `IsSpellPassive`, `IsCurrentCast`) also takes a spell name or `"spellId:N"` in place of the slot. A name brings its own book; an id takes the book from the second argument. The three refusals are the DLL's lines |
| spell lookups | `GetSpellIdForName` answers `0` for an unknown name, `GetSpellSlotTypeIdForName` answers `0, "unknown", 0`, `GetSpellNameAndRankForId` raises `Spell not found`, `IsSpellUsable` and `IsSpellInRange` raise on a bad argument, and `IsSpellInRange` carries the range's name as a fourth return |
| auras | `GetPlayerAuraDuration(slot)` reads the raw 0-based slot (0-31 buffs, 32-47 debuffs) from the aura model and answers `spellId, remainingMs, expirationMs`, `0, 0, 0` for an empty slot. `CancelPlayerAuraSlot` and `CancelPlayerAuraSpellId` answer `1` or `0`. The aura columns of `GetUnitData` are 48 wide and zero-filled |
| spell power | `GetSpellPower(school)` answers seven numbers; the net is the positive part less the negative one |
| items | `GetItemStats` answers `nil` for an uncached item and carries its damage, stat and resistance columns as fixed-width 1-based arrays; `GetItemStatsField`, `GetSpellRecField` and `GetUnitField` raise `Unknown field name`; `GetItemLevel` raises for an uncached item. `FindPlayerItemSlot` and `UseItemIdOrName` search the doll before the bags (`nil, inventorySlot` for a worn item). `GetBagItems` lists a worn bag that is empty. `GetAmmo` answers one `nil` without ammo |
| trinkets | `GetTrinkets` is a list of rows keyed `itemId`, `bagIndex` (absent for a worn one), `slotIndex`, `trinketName`, `itemLevel`, `texture`, worn ones first. `UseTrinket` answers `1`, or `-1` for an empty slot |
| raid marks | `GetRaidTargets` is always eight entries, the zero GUID for a free mark. `SetLocalRaidTargetIndex` answers `1` and raises on a bad index |
| queue | `QueueScript` defaults to priority 1 and raises its usage line; `DisenchantAll` raises without the spell in the book |
| key events | `KEY_DOWN` and `KEY_UP` carry the mod's own key enum: modifiers 0-2, space 32, digits and letters as ASCII, the punctuation and numpad bank from 256, the navigation bank from 512, `F1`-`F12` from 768. The fourth argument is whole milliseconds. This settles the key-code question recorded earlier in this file |
| unit events | the `*_GUID` events and `UNIT_COMBAT_GUID` fire for every unit when `NP_EnableUnitEventsGuid` is set or a listener is registered; the token CVars do not narrow them |
| SuperWoW | `SetMouseoverUnit` answers `1` when the token ends up naming a unit |

`GetNampowerVersion` reports 4.6.1, the maintainer's choice for compatibility. All 63 functions
of 4.6.1 are defined; these behaviours behind them do not match it: the DLL fires each stock unit event a second time with a raw GUID
as its first argument, and `NP_EnableUnitEventsMouseover`, `Party`, `Raid`, `Pet` and
`GuidFiltering` narrow those and the stock token events; here the stock events fire as the
reference client fires them and the five rows are stored only. `QueueScript` outside a queue
window waits for the next one where the DLL runs the script at once. `GetBagItems` and
`GetBagItem` do not reach the bank bags or the keyring. `GetUnitField` does not fall back to
the party-member record for a unit out of sight. The `copy` argument of the table verbs is
accepted and every call answers a fresh table. The `target` argument of `UseTrinket` and
`UseItemIdOrName` is accepted and ignored: an item used at a named unit is not something the
stock interface sends. `CancelPlayerAuraSpellId` with `ignoreMissing` answers `1` and sends
nothing. `GetSpellSlotTypeIdForName` answers the true slot for the first spell of a book,
where the DLL answers `0`. The file and account verbs stay inside `CustomFiles`.

Left out for want of data: an item's `duration` column answers `0`; `rangedModRange` is the
float the descriptor holds; a spell that exists but is not in the book answers `nil` from
`IsSpellUsable`, since the usability rule reads the book entry.

## SuperWoW and UnitXP_SP3: brought to the DLLs' shapes

| area | what answers |
|---|---|
| unit grammar | a GUID, `markN`, and either with `target` or `owner` behind it name a unit in every verb that takes a token. A GUID no live token names is asked of the app and answers from the next frame (`UiScript::guid_asks`, `set_guid_units`); the ask lapses when nothing repeats it. `SetMouseoverUnit` takes the same grammar |
| `Usage:` raises | `UnitPosition`, `TrackUnit`, `UntrackUnit`, `CanLootUnit`, `UnitNameplate`, `GetMapBoundaries`, `GetMapPositionWorldLoc`, `GetQuestIDForLogIndex`, `GetQuestLinkForLogIndex` and `GetQuestLinkForID` raise the DLL's own usage line on a missing or mistyped argument. A token naming nothing still answers nil |
| `GetActionText` | `text, type, id` on a filled slot: `"MACRO"` with the index `GetMacroInfo` takes, `"ITEM"` or `"SPELL"` with the id. The text of a spell or item slot stays nil; an empty slot is a single nil |
| `SpellInfo` | the fourth and fifth values are the spell's `SpellRange.dbc` row, unmodified; nil with no range table |
| `GetSpeed` | `runSpeed, swimSpeed`, the speed block's two rates |
| `UnitMana`, `UnitManaMax` | a druid's own unit appends its mana pool |
| `GetContainerItemInfo` | a lone item with a finite charge pool answers its charges as a negative count |
| `UnitXP` gate | two arguments reach the dispatcher; one argument is the stock experience getter. Words are read as the DLL reads them (a number is a word, a numeric string is a number) |
| `distanceBetween` | the five meters: `ranged` (both combat reaches off), `meleeAutoAttack` (the planar distance less the swing reach; the plain distance across six yards of height), `AoE`, `chains` (bounding radii), `Gaussian` (centre to centre). Either unit may be any token or GUID; with no world position for a pair it falls back to the measured reach |
| `inSight`, `behind` | `true`, `false`, or nil for a unit that is not there; `behindThreshold` reads and sets the angle |
| `target` | every mode answers `true` or `false` in the call and reads the pool the app publishes each frame (`set_unitxp_scan`: attackable units within 100 yards with position, line of sight and view angle). `nearestEnemy`, `mostHP`, `worldBoss`, the plain cycle in GUID order, the distance-banded cycle, the marked cycle with its order string, `rangeCone` (2.2), `farRange` (41), and the in-combat filter. The choice goes out through the selection queue `TargetUnit` uses |
| `timer` | `arm` answers ids from 1, `disarm` answers whether the id was armed, `size` counts |
| `notify`, `onEvent`, `version`, `performanceProfile`, `gameLocale` | the DLL's return shapes; `notify` raises the window's attention request |
| switches and numbers | the nameplate, camera, frame-cap and combat-text words store their value, clamp it as the DLL does and answer it back. `modernNameplateDistance` is the `NameplateOcclusion` CVar and `hideCritterNameplate` the inverse of `nameplateShowCritters` |
| `weatherAlwaysClear` | applied: a suppressed rain, snow or sandstorm arrives as clear weather |
| `hideEXPtext` | applied: the floating experience number is not spawned |

Left out on purpose: the camera words (`cameraHeight`, `cameraPitch`, the two displacements,
`cameraFollowTarget`, `cameraOrganicSmooth`, `cameraPinHeight`) and `FPScap` /
`backgroundFPScap` are stored and answered and move nothing, since they are the DLL's own
camera and frame pacing. `addCombatText` answers `false` and `combatTextSP3` stores its
settings: the DLL's second combat-text layer is not drawn. `prioritizeTargetNameplate`,
`prioritizeMarkedNameplate`, `nameplateCombatFilter` and `showInCombatNameplatesNearPlayer`
are stored only. `screenshot` writes nothing and `notify "systemSound"` plays nothing.
`debug "breakpoint"` answers nil. `SetMouseoverUnit` keeps nampower's `1`-or-nil return.
`CombatLogAdd` ignores a bad argument instead of raising. `ImportFile`, `ExportFile` and the
clipboard verbs are outside this pass. A GUID is written as sixteen hex digits, with or without
`0x`, or as `0x` and eight; shorter spellings are not read as GUIDs. The app-side verbs that
act on a unit (`TargetUnit`, `CastSpellByName` with a unit, the interact verbs) resolve the
stock tokens only, so a GUID handed to one of them does nothing.

Left out for want of data: `GetSoundDevices`, `GetNumSoundDrivers`, `GetLoadedSoundDriver`
and `GetSoundDriverName` are undefined, since the audio back end has no driver list that
matches the DLL's. `GetWeaponEnchantInfo` and `GetWeaponEnchantID` answer for the player
only; another player's weapon enchants are not fed. `UnitPosition` is nil for a party, raid
or pet token out of sight. `UnitBuff` and `UnitDebuff` answer for the tokens the aura feed
pushes, not for a GUID. `GetQuestLinkForID` answers quests in the log only. A `/tooltip`
first line in a macro does not lend the macro a spell's count and cooldown.
`GameTooltip:SetHyperlink("quest:…")` draws nothing. `UNIT_CASTEVENT` has no `MAINHAND` or
`OFFHAND` rows. `behind` does not apply the DLL's extra rule for a creature that is
targeting the player. The `HealingText`, `SelectionCircleStyle` 2-4, `InterfaceVolume` and
`NameplateMotion` 2-3 CVars are stored only.

## ClassicAPI XML: the later-client loader features

Every row is an addition: an element that uses none of them loads as 1.12 loads it.

| feature | what the loader does |
|---|---|
| `parentKey`, `parentArray` | the object is stored on its parent under the key, or appended to the parent's list, before any `OnLoad` runs. Frames, layer textures, font strings, mask textures, a button's state textures and label, a bar's texture, animation groups and animations |
| `<KeyValues>` | each `<KeyValue key= value= type= keyType=>` is written on the object; the types are `string`, `number`, `boolean`, `nil` and `global` (a dotted path from `_G`). A template's entries are written before the element's own |
| `mixin`, `secureMixin` | each named global table is copied onto the object, a template's before the element's own, all before the keys and `OnLoad`. A name that is no table warns `Couldn't find mixin: NAME` |
| script `method=` | the handler calls the object's field of that name with the script's arguments. The field is looked up when the script runs |
| script `inherit=` | `prepend` runs the handler before the one a template gave, `append` after it; without the attribute a handler replaces |
| `inherits` lists | names separated by commas or spaces apply left to right; a name that is no template warns `Couldn't find inherited node: NAME` and the rest still apply |
| `<Anchor>` | `x=` and `y=` are the offset when there is no `<Offset>` child; `relativeKey=` is a path from the object (`$parent`, then keys), resolved after the siblings exist |
| `intrinsic="true"` | the element defines a frame type: its name is a tag for later XML and a first argument for `CreateFrame`. The type is built over a stock type or over another defined type, and its handlers are parts under the frame's own (`intrinsicOrder="precall"` or `"postcall"`) |
| type tags | `<Cooldown>`, `<EventFrame>`, `<EventButton>`, `<EventScrollFrame>`, `<EventEditBox>` and every defined type build the same frame `CreateFrame` builds |
| textures | `atlas=` and `useAtlasSize=` reach `SetAtlas`; `textureSubLevel=` on a region or on its `<Layer>` reaches `SetDrawLayer`; `mask=` reaches `SetMask`; `useParentLevel=` reaches `SetUsingParentLevel` |
| `<MaskTexture>` | built with `CreateMaskTexture`; its `<MaskedTextures>` children name the textures it masks by `childKey` or `target`, attached once every layer of the frame exists |
| `<Animations>` | on a frame, texture or font string: each `<AnimationGroup>` with `looping`, `setToFinalAlpha` and its initial offset, and each `<Alpha>`, `<Translation>`, `<Scale>`, `<Rotation>`, `<Path>` or `<Animation>` with its timing, order, smoothing, target and numbers, `<Origin>` and `<ControlPoints>`. A group's and an animation's `<Scripts>` are set, and their `OnLoad` runs as the object is built |
| script names | `OnCharComposition` and `OnTooltipSetFrameStack` are names `SetScript`, `GetScript` and `HasScript` accept, beside `OnAttributeChanged`, `OnEnable`, `OnDisable`, `OnMinMaxChanged` and `OnCooldownDone` |
| button fonts | `<NormalFont style="X">` and its siblings name the font object as `inherits=` does |

Left out on purpose: a `method=` handler finds its function at call time and not at load time,
so a mixin applied in `OnLoad` or a field replaced later is the one that runs. `DropdownButton`
is not a built-in type; an XML file that defines it with `intrinsic="true"` registers it like
any other. A type name that is already a stock type, a template or a type defined earlier is
refused with a warning; a definition of a built-in composed type (`EventFrame`, `Cooldown`)
is skipped in silence and the built-in stays. `OnCharComposition` and
`OnTooltipSetFrameStack` are stored and never fired: there is no input-method composition and
no frame-stack tooltip. `secureMixin` copies as `mixin` does, since nothing here is protected.
`textureSubLevel` is stored and read by the paint order; no getter answers it, as
`GetDrawLayer` answers the layer alone. Animations inherit nothing: `inherits=` on an
`<AnimationGroup>` or an animation is not read, and neither is `virtual="true"` on one. The
mouse-half attributes (`mouseClickEnabled`, `mouseMotionEnabled`, `propagateMouseInput`) and
the frame attributes `flattenRenderLayers`, `ignoreParentAlpha`, `ignoreParentScale`,
`fixedFrameStrata`, `fixedFrameLevel`, `dontSavePosition` and `protected` are not read. A
`relativeKey` that never resolves warns `Couldn't find relative frame: PATH` and sets no
anchor.

Left out for want of data: `scale=` on a plain frame (the 1.12 loader's read of it is
untraced, so the attribute stays ignored outside a model pane). Atlas names: none is built
in, so `atlas=` draws only what a script registered before the file loaded.

## ClassicAPI's Lua utility layer: the later clients' shared helpers

The general-purpose helpers the later clients' FrameXML gives every addon: mixins and factories,
containers, maths, formatting. Each topic is a Lua file under `compat/classic_api/lua/`, run as
the VM is made and before any FrameXML, so an addon finds them at file scope. Every name is
beyond 1.12 and is listed in `reference_surface.rs`.

| group | what is answered | file |
|---|---|---|
| maths | `Round`, `Clamp`, `Saturate`, `Lerp`, `Wrap`, `ClampMod`, `Sign`, the distance and angle helpers, `DeltaLerp`/`FrameDeltaLerp`, `RoundToNearestMultiple`, `RoundToSignificantDigits` (decimal places, as the later clients' does), `CreateCounter`, `AccumulatorMixin` with `Reset`, `MathUtil` | `math.lua` |
| time | `SECONDS_PER_*`, `ConvertSecondsToUnits`, `SecondsToClock` (hours past the last whole day), `SecondsToMinutes`, `MinutesToSeconds` | `time.lua` |
| tables | the bare helpers (`CopyTable`, `tContains`, `tCompare`, `tFilter`, `tInvert`, `tInsertUnique`, `FindInTable*`, `GetKeysArray`, `GetOrCreateTableEntry*`, `CreateTableEnumerator`, `ipairs_reverse`, `SafePack`/`SafeUnpack`/`SafeLength`, `CollectTableDifferences`, `FindSortedIndex`, …), the whole `TableUtil` including `CreatePriorityTable`, and `SortUtil` | `tables.lua` |
| strings and typed text | `StringUtil.RemoveTrailingSpaces`, `StringContains`, `StringSplitIntoTable`, the confirmation and non-empty readers, `StringToBoolean`, `ValueToBoolean` | `strings.lua` |
| colours | every `ColorMixin` member, `CreateColor` and the hex and byte constructors, the class colour readers, `C_UIColor.GetColors()` and the colour globals it can source | `color.lua` |
| textures | markup builders, `GetTexCoordsByGrid`, `SetClampedTextureRotation`, `ClearClampedTextureRotation` | `textures.lua` |
| functions | `GenerateClosure`, `GenerateFlatClosure`, `GetValueOrCallFunction`, `ExecuteFrameScript`, `CallMethodOnNearestAncestor`, `IteratePools`, `IterateTables`, `FunctionUtil.SafeInvokeMethod`, `AddSourceLocationExclude` | `functions.lua` |
| callbacks | `CallbackRegistryMixin` (owners, bound arguments, declared events, deferred registration, handles), `EventRegistry` (counted frame events), `EventUtil` (all eight), `CallbackHandleContainerMixin` | `callbacks.lua` |
| pools | object, frame, texture, mask-texture and font-string pools with a capacity, the frame and font-string pool collections, the reset functions, the secured and unsecured spellings, `CreateTemplateInfoCache`, `CreateFrameFactory` | `pools.lua` |
| pixels | `PixelUtil`, a pixel being `768 / screen height` UI units at scale 1 | `pixel.lua` |
| data | `EnumUtil`, `Flags_*`, `FlagsUtil`, `FlagsMixin`, `DirtyFlagsMixin`, `CircularBufferMixin`, `DataProviderMixin`, `IndexRangeDataProviderMixin`, `TreeDataProviderMixin`, `LinearizedTreeDataProviderMixin` and their constructors | `data.lua` |
| geometry | `Vector3D*`, `Vector4D*`, `RectangleMixin`, `EasingUtil`, Catmull-Rom splines | `geometry.lua` |
| formatting and links | `FormatLargeNumber`, `GetMoneyString`, `FormatPercentage`, `FormatFraction`, `FormatValueWithSign`, `ReplaceGenderTokens`, `FormattingUtil`, `LinkUtil` (building and parsing), `LinkTypes`, the hyperlink readers | `formatting.lua` |
| frames | `FrameUtil`, `DoesAncestryInclude`, the top-level-parent switch, `AnchorMixin`, `GridLayoutMixin`, `AnchorUtil` layouts, `RegionUtil`, the `GameTooltip_*` line helpers, `ScriptAnimationUtil`, `InputUtil`, `InterpolatorMixin`, `SmoothStatusBarMixin`, `CooldownFrame_Set`/`_Clear`/`_SetDisplayAsPercentage` | `frames.lua` |
| objects | `Spell`, `ContinuableContainer`, `PlayerLocation`, `AuraUtil`, `SecureTypes`, `TaggableObjectMixin`, `SpellBookItemLocation` | `continuables.lua` |
| items | every `ItemMixin` member, `Item:DoItemsMatch`, `ItemLocationMixin:IsEqualToBagAndSlot`/`IsEqualToEquipmentSlot`, `ItemLocation:ApplyLocationToTooltip` | `item_mixin.rs`, `item_location.rs` |
| player | `PlayerUtil` (class name, id, file, info, colour, current speed), `GetNameAndServerNameFromGUID`, `BASE_MOVEMENT_SPEED` | `player_util.lua`, `player_util.rs` |
| constants | `INVSLOT_*`, `EQUIPPED_FIRST`/`_LAST`, `CLASS_SORT_ORDER`, `MAX_CLASSES`, `PLAYER_FACTION_GROUP`, the equipment-set markers, `CAT_FORM`/`BEAR_FORM`, `LIST_DELIMITER` | `constants.lua` |
| macro icons | `IconDataProviderMixin` and `IconDataProvider_GetAllIconTypes` | `icons.lua` |
| under the layer | `IsLoggedIn`, `IsUnitToken`, `C_EventUtils.IsEventValid` (the 1.12 event table and the events the libraries add), `ClassicAPI.wipe`; the EditBox mode read-backs `IsAutoFocus`, `IsMultiLine`, `IsNumeric`, `IsPassword` (1.12's own, 1 or nil); `FontString:IsTruncated`, `SetToDefaults` on a font string and a texture, `Texture:SetColorFill`, `Texture:IsObjectLoaded` | Rust beside the files |

What a caller of an earlier version of these sees differently: a callback registry keeps one
callback per owner per event, mints a number for a missing owner, refuses a number as an owner and
raises on an event it has not declared unless undefined events are allowed; the frame-event
methods are `EventRegistry`'s and not the mixin's. `CreateVector2D()` leaves the components nil.
`IsPlayerGuid(nil)` is true before the player is known. `tInvert` without a table raises, and so
does `StringContains` with text that is not a string. `SafeLength` reads a string's length.
`CreateCounter` steps before it answers. `ExecuteFrameScript` reports a raising handler through
the error handler instead of raising. `PixelUtil` sizes a pixel by the screen height. A pool's
reset function hears `new` on the object it made.

Left out on purpose, as subsystems of their own or as replacements of 1.12's FrameXML: the scroll
box views and `ScrollUtil` (about 6,600 lines in the DLL's addon), the menu system (about 5,600),
the debug tools, table inspector, frame stack and profiler (about 3,700), the event trace window
(about 1,400), the API documentation browser (about 1,200), the slash-command registry (about
1,200), the layout-frame templates (about 1,000), the
grid layout manager (about 700), `SharedUIPanelTemplates` (about 500), `TableBuilder` (about
500), `MixinUtil` (about 450) and the secure state drivers with the `SecureButton_*` helpers
(about 350). The stock `ActionButtonDown`/`Up`, `SetItemRef`, `ChatFrame_OnHyperlinkShow`,
`CooldownFrame_SetTimer`, `ToggleGameMenu`, `MouseIsOver`, `MacroFrame_Update` and
`DressUpItemLink` stay 1.12's, so `LinkUtil.RegisterLinkHandler` and `LinkUtil.ProcessLink` are
not built: nothing would call a registered handler. Also not built: `GameTooltip_ShowCompareItem`, `AnimTransitionMixin`,
`SequencerMixin`, `TimedCallbackMixin`, `CreateObjectUpdater`, `ObjectCache_Create`,
`CallbackRegistrantMixin`, `ExportUtil`, `ProxyUtil`, the item and spell event listeners,
`Button:RegisterForMouse`, `GetSourceLocation`, `SetFrameStack`, and the later clients' locale
strings beyond the stat names. `AddSourceLocationExclude` records its file names and nothing reads them yet.

Left out for want of data: the colour globals beyond the item qualities and the few the
specification documents by value (1.12 ships no `GlobalColor` table), with them
`PLAYER_FACTION_COLORS`, `GetFactionColor` and `BAG_ITEM_QUALITY_COLORS`, the `BACKDROP_*`
tables and `SOUNDKIT`. `FACTION_LABELS` waits on the faction names FrameXML sets after this
layer loads. Spell records are local, so a wait on a spell runs at once and a
`ContinuableContainer` of spells is satisfied immediately.

## ClassicAPI inline art: `|T…|t` and `|A…|a` in text

ClassicAPI backports the later clients' inline texture markup to the text renderer, and the realm's
addons rely on it: `GetCoinTextureString` returns coin icons over `UI-MoneyIcons`, and pfUI's money
formatter, race icons and faction emblems are built from it. Every FontString draws it — tooltip
lines, chat and message frames, edit boxes and SimpleHTML blocks — and every measure counts it, so `GetStringWidth`, `GetUnboundedStringWidth`, `GetWrappedWidth`,
`SetTextToFit`, wrapping, justification, the ellipsis and the edit-box caret all agree with the
drawn line.

| Escape | Fields | Meaning |
|---|---|---|
| `\|Tpath:h:w:x:y:tw:th:l:r:t:b:R:G:B\|t` | all after the path optional | `h` 0 is the line's font height; `w` 0 or absent is square; `x`, `y` shift the art (y up) and not the text after it; the crop is in texels of a `tw` × `th` sheet and needs all six; `R G B` is a 0..255 vertex colour |
| `\|A:name:h:w:x:y\|a` | after the name optional | a `C_Texture.RegisterAtlas` name; `h` 0 is the atlas's own height, `w` 0 keeps its shape |

Sizes are relative to a 14-point font: the art grows and shrinks with the text, and steps whole
pixels like a glyph. The art samples what a Texture region of that path would; an icon whose file
the archives lack draws nothing and keeps its room, so nothing reflows when art arrives. Inside a
link the icon belongs to the link. A malformed escape — no path or name, a field that is not a
number, a negative size, an atlas nobody registered — draws nothing and takes no room, and the rest
of the line is untouched; an open with no close on its line is no escape and reads as text. The
ellipsis backs off over an escape whole. An edit box counts an icon as one letter and one caret
step.

Shown as text instead of drawn, as the specification says: lines other players typed (the escape
reaches the window, `arg1` and the bubble with its pipe doubled) and `SendSystemMessage` lines.
Chat bubbles, whose text is plain, show an icon escape as text too.
Not drawn: the drop shadow (icons have none), the login and character screens and the loading-screen
tips (`bevy_ui` text, where the escape draws nothing), and the floating combat numbers and world
nameplates, whose text the client composes. A name registered after a text was measured
re-measures that text. Not replicated: the specification's note that below a UI scale of 1 the art
draws smaller than the text by the UI scale; here it always matches the text it sits in.

## ClassicAPI tooltip scripts, templates and the options window (PrettyOctoTooltip)

PrettyOctoTooltip redraws every tooltip as a panel of its own from the data ClassicAPI hands an
addon when a tooltip is filled. Its port layer (`Octo/`) reads the tooltip scripts, the reader
methods, three templates and the Interface Options window; all of them are the client's now, so
any addon written for the DLL finds them.

| Surface | What it does here |
|---|---|
| `OnTooltipSetItem`, `OnTooltipSetSpell`, `OnTooltipSetUnit`, `OnTooltipSetGameObject` | Frame scripts (`SetScript`, `GetScript`, `HookScript`). Each fires once a content `Set*` has written its last line, the sell price's `OnTooltipAddMoney` included, and the world unit and object hovers fire theirs. The getter for the kind already answers inside the script. The aura verbs (`SetUnitBuff`, `SetUnitDebuff`, `SetPlayerBuff`, `SetUnitAura`) fire none. A tooltip with no such script pays one registry read per fill and nothing per frame |
| `GameTooltip:GetSpell()` | The rank is `""` for a spell without one. An aura's tooltip names its spell, and so does a spell shown by its name while its tooltip data is in flight |
| `GameTooltip:GetGameObject()` | `(name, id, guid)`: the spawn's guid third, as `UnitGUID` writes one |
| `MinimalScrollBar`, `WowClassicScrollBar`, `WowTrimScrollBar` | One vertical bar on 1.12's scroll bar art, for `CreateFrame("EventFrame", …)` or any frame type: steppers that repeat while held, a draggable thumb, a track that pages, the wheel. It holds a position, the share in view and the step as fractions; `OnScroll` is sent for a move the player makes, never for a position set from code |
| `InsetFrameTemplate` | A half-alpha black well at its parent's level, its texture as `.Bg` |
| Lua-built templates | `CreateFrame` and `C_XMLUtil` read them after FrameXML's own; a FrameXML template of the same name wins |
| `InterfaceOptions_AddCategory`, `InterfaceOptionsFrame_OpenToCategory`, `InterfaceOptionsFrame_Show` | The later clients' options window: categories with children that start collapsed, Okay, Cancel (and Escape) calling every panel's handler, Defaults the shown panel's, `refresh` on show. The window and an AddOn Options button under the game menu's Options button are built the first time an addon lists a panel or opens the window, so the stock menu is untouched until then. A panel gets 395 by 470 |
| `print`, `setprinthandler`, `getprinthandler` | The arguments as text, joined by spaces, to `DEFAULT_CHAT_FRAME` through a replaceable handler; a raising handler is reported, never raised |
| `ITEM_MOD_*_SHORT` | The stat names `C_Item.GetItemStats` keys by, in English; a realm `GlobalStrings.lua` that has them replaces them |

Left out on purpose:

- `WowTrimHorizontalScrollBar` and the ScrollBox system the bars belong to (`WowScrollBox`,
  `ScrollUtil`, the views and data providers): a subsystem of its own, and the bar works without it.
- XML `inherits=` does not see the Lua-built templates; `CreateFrame` and `C_XMLUtil` do.
- `InterfaceOptionsListButtonTemplate` as a template name: the window's rows are built without one.
- The Interface Options window's Categories list, which later clients fill with the game's own
  settings: those live in this client's own options window.

Left out for want of data:

- The stat names in other locales: ClassicAPI ships them translated, and 1.12's own strings word a
  stat only as a whole line.

An addon conflict, not the client's: a 1.12 port of AceConfigDialog-3.0 (the copy MasterTradeSkills
bundles) replaces `InterfaceOptions_AddCategory` and `InterfaceOptionsFrame_OpenToCategory` with
versions that take only AceGUI widgets. An addon that loads after it and lists a plain frame panel
raises inside that library, as it does on the real client with the DLL.

### Tooltip clears: `SetText` is a clear

| Surface | What it does here |
|---|---|
| `GameTooltip:SetText(text, ...)` | Clears the tooltip as `ClearLines` does before it writes line 1: every line and the item, spell, unit or object it showed go, and `OnTooltipCleared` fires once. `GetItem`, `HasItem` and the other ClassicAPI getters answer nothing afterwards, however many lines are added back |

An addon conflict, not the client's: Tmog rebuilds an equipment tooltip after the game fills it,
with `SetText` for the name and the old lines added back under its "Collected" or "Not collected"
line. PrettyOctoTooltip reads the `OnTooltipCleared` that rebuild fires as the item going away and
puts the game's tooltip back one frame after drawing its panel, so a bag hover of equipment shows
the panel for a frame and then the plain tooltip. A paperdoll slot, which fills again every frame,
draws the panel each frame and restores the plain tooltip each frame behind it. Comparison tooltips
are not Tmog's and keep their panels. The real client with the DLL clears the same way. Tmog
writing its status into the lines in place (moving each line down one through the line font
strings, then one `AddLine` for the last) keeps the item, and the panel stays.

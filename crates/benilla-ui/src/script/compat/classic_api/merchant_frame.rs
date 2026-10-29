//! ClassicAPI's `MerchantFrame` namespace (`C_MerchantFrame`) and the two `Mail` link getters —
//! both small, both over state benilla already pushes (`script/merchant.rs`'s `Model.merchant`,
//! `script/mail.rs`'s `Model.mail`/`mail_send_item`). Signatures from the upstream repo's own
//! `docs/API.md`.
//!
//! Not built, and why:
//! - `IsMerchantItemRefundable` — item refunds are a 4.x feature (the "refund window" with its
//!   own server-side purchase record). 1.12 has buyback instead, which is a different mechanism
//!   and already exposed by the stock buyback verbs. Answers `false`, which is the truthful answer
//!   on this client rather than a stub: no purchase here is ever refundable.
//!
//! `SellAllJunkItems` **is** built, and the reasoning that once left it a no-op was wrong. It
//! read the one-click junk sale as "a later-era vendor feature" and stubbed it on those grounds —
//! but the era-specific part is only the *button*, which the addon draws itself. Selling is
//! ordinary 1.12: every vanilla auto-vendor addon loops its bags and sells each grey through the
//! container-use path, and this client already carries that path end to end
//! (`merchant_cursor_sells` → `CMSG_SELL_ITEM`, `ui_merchant/mod.rs`). Stubbing it meant pfUI's
//! Sell Grey Items button enabled itself off a truthful `GetNumJunkItems` and then did nothing
//! when clicked — the worst of the three possible answers.
//!
//! `IsSellAllJunkEnabled` still answers `false`: it gates the *stock* later-client vendor button,
//! which this client does not draw, and nothing in the installed set reads it.

use mlua::{Lua, Table, Value};

use crate::script::Model;

/// Poor quality, the "junk" grey every vendor-cleanup addon means.
const QUALITY_POOR: u32 = 0;

/// The carried bags a junk sweep looks at: backpack plus the four worn bags, the same range
/// `C_Container`'s own free-slot total covers.
const CARRIED_BAGS: [i64; 5] = [0, 1, 2, 3, 4];

/// What a junk sweep can see in the carried bags: the grey stacks, and the occupied slots it
/// **cannot judge** because their quality has not resolved yet (`ContainerSlot::quality` is `None`
/// until the item's template is in hand — `ui_items::feed`'s no-template arm).
///
/// Shared by the count and the sweep so the two can never disagree about what they are looking at,
/// and so the count — which is the gate every caller actually stands behind — can say why it
/// answered zero.
fn junk_survey(model: &Model) -> JunkSurvey {
    let mut grey = Vec::new();
    let mut unjudgeable = Vec::new();
    let mut occupied = 0usize;
    for bag in CARRIED_BAGS {
        let Some(c) = model.containers.get(&bag) else {
            continue;
        };
        for (slot, s) in &c.slots {
            if s.item_id == 0 {
                continue;
            }
            occupied += 1;
            match s.quality {
                Some(QUALITY_POOR) => grey.push((bag, *slot)),
                Some(_) => {}
                None => unjudgeable.push((bag, *slot, s.item_id)),
            }
        }
    }
    JunkSurvey {
        grey,
        unjudgeable,
        occupied,
    }
}

/// [`junk_survey`]'s answer.
struct JunkSurvey {
    /// `(bag, slot)` per grey stack, the set both the count and the sweep act on.
    grey: Vec<(i64, u32)>,
    /// `(bag, slot, item id)` per occupied slot whose quality has not resolved.
    unjudgeable: Vec<(i64, u32, u32)>,
    /// Every occupied carried slot, the denominator the other two are read against.
    occupied: usize,
}

/// `junk_survey`'s unjudgeable list as one sentence, up to twelve slots named with their item ids.
fn unjudgeable_line(unjudgeable: &[(i64, u32, u32)]) -> String {
    let shown: Vec<String> = unjudgeable
        .iter()
        .take(12)
        .map(|(bag, slot, id)| format!("({bag},{slot}) item {id}"))
        .collect();
    format!(
        "{} carried slot(s) have no item template yet, so their quality is unknown and a grey \
         among them is neither counted nor sold: {}{}",
        unjudgeable.len(),
        shown.join(", "),
        if unjudgeable.len() > 12 { ", …" } else { "" }
    )
}

pub(super) fn install(lua: &Lua) -> mlua::Result<Table> {
    let t = lua.create_table()?;

    // GetItemInfo(slot): the merchant row as a named table where the stock `GetMerchantItemInfo`
    // returns a positional run. `None` fields are the app's "template still in flight" state, and
    // stay absent rather than becoming empty strings a caller would print.
    t.set(
        "GetItemInfo",
        lua.create_function(|lua, slot: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(it) = model
                .merchant
                .as_ref()
                .and_then(|m| m.items.get(slot.wrapping_sub(1)))
            else {
                return Ok(Value::Nil);
            };
            let row = lua.create_table()?;
            if let Some(n) = &it.name {
                row.set("name", n.as_str())?;
            }
            if let Some(tex) = &it.texture {
                row.set("texture", tex.as_str())?;
            }
            row.set("price", it.price)?;
            row.set("stackCount", it.quantity)?;
            row.set("numAvailable", it.num_available)?;
            row.set("itemID", it.item_id)?;
            if let Some(link) = &it.link {
                row.set("hyperlink", link.as_str())?;
            }
            if let Some(max) = it.max_stack {
                row.set("maxStack", max)?;
            }
            if let Some(stats) = &it.stats {
                row.set("quality", stats.quality)?;
            }
            // 1.12 vendors take money only — no honor/arena/currency cost slots exist.
            row.set("extendedCost", false)?;
            row.set("isPurchasable", true)?;
            Ok(Value::Table(row))
        })?,
    )?;

    // GetBuybackItemID(slot): the stock buyback verbs answer name/texture/price but never the
    // item id, which is the whole gap this closes.
    t.set(
        "GetBuybackItemID",
        lua.create_function(|lua, slot: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model
                .merchant
                .as_ref()
                .and_then(|m| m.buyback.get(slot.wrapping_sub(1)))
                .map(|it| it.item_id)
                .filter(|&id| id != 0))
        })?,
    )?;

    // GetNumJunkItems(): grey-quality stacks in the carried bags. Real, because `ContainerSlot`
    // tracks quality per slot; counts stacks, not items, which is what a "sell N junk" prompt
    // means.
    t.set(
        "GetNumJunkItems",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let JunkSurvey {
                grey,
                unjudgeable,
                occupied,
            } = junk_survey(&model);
            // **This is the gate, not the sweep.** pfUI's Sell Grey Items button reads this and
            // returns without ever calling `SellAllJunkItems` when it answers zero
            // (`modules/autovendor.lua`'s `SellJunkAndReport`), so a diagnostic that only lived in
            // the sweep could not be reached by the one path grom actually clicks — which is why
            // his report of greys not selling came back with nothing in the log.
            //
            // Said once per distinct answer (`record_warning_once` keys on the text), and only
            // when there is something to explain: a truthful zero with nothing unresolved is
            // silent.
            if grey.is_empty() && !unjudgeable.is_empty() {
                let line = unjudgeable_line(&unjudgeable);
                model.record_warning_once(format!(
                    "GetNumJunkItems answered 0 of {occupied} occupied carried slot(s), and {line}"
                ));
            }
            Ok(grey.len() as i64)
        })?,
    )?;

    t.set(
        "IsSellAllJunkEnabled",
        lua.create_function(|_, ()| Ok(false))?,
    )?;
    // SellAllJunkItems(): queue every grey stack in the carried bags for sale, by the same rule
    // `GetNumJunkItems` counts them with — the two must not be able to disagree, or a button
    // gated on the count sells a different set than it promised.
    //
    // Queued rather than sold here: `benilla-ui` holds no socket, and the slot → item guid
    // resolution is the app's (`ui_merchant`'s drain), which is also what makes an emptied slot
    // a silent no-op instead of a wire error. Selling by guid means the whole batch can go out
    // in one frame without aliasing — each packet names its own item, so nothing shifts under
    // the ones behind it.
    t.set(
        "SellAllJunkItems",
        lua.create_function(|lua, ()| {
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let JunkSurvey {
                grey: junk,
                unjudgeable,
                occupied,
            } = junk_survey(&model);
            // Every occupied slot this sweep could not judge, by the same survey the count uses —
            // the two must not be able to disagree, or a button gated on the count sells a
            // different set than it promised.
            if !unjudgeable.is_empty() {
                let line = unjudgeable_line(&unjudgeable);
                model.record_warning_once(format!("SellAllJunkItems: {line}"));
            }
            // And what it did queue, which is the other half of the answer: if the sweep names
            // slots and nothing sells, the fault is past here — in the slot → item-guid
            // resolution (`ui_merchant`'s drain, which warns when it finds none) or in a server
            // that refuses the sale.
            model.record_warning_once(format!(
                "SellAllJunkItems queued {} grey stack(s) of {occupied} occupied carried slot(s): \
                 {}",
                junk.len(),
                junk.iter()
                    .take(12)
                    .map(|(b, sl)| format!("({b},{sl})"))
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
            model.merchant_junk_sells.extend(junk);
            Ok(())
        })?,
    )?;
    t.set(
        "IsMerchantItemRefundable",
        lua.create_function(|_, _slot: usize| Ok(false))?,
    )?;

    Ok(t)
}

/// The two `Mail` bare globals, which are their own namespace upstream but share this file rather
/// than carry one each. Both return `(link, itemID)`, and both take the optional
/// `attachmentIndex` for pass-through compatibility — 1.12 mail holds one attachment per message,
/// so anything but `nil`/`1` answers nothing, exactly as upstream documents.
pub(super) fn install_mail_globals(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();

    // GetSendMailItemLink([attachmentIndex]): the outgoing slot's attached item. Real per-instance
    // link, because the attachment is still a live cursor item until the mail sends and the app
    // pushed its full link.
    g.set(
        "GetSendMailItemLink",
        lua.create_function(|lua, attachment: Option<usize>| {
            if !matches!(attachment, None | Some(1)) {
                return Ok(mlua::MultiValue::new());
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(it) = model.mail_send_item.as_ref() else {
                return Ok(mlua::MultiValue::new());
            };
            let Some(link) = it.link.as_ref() else {
                return Ok(mlua::MultiValue::new());
            };
            Ok(mlua::MultiValue::from_vec(vec![
                Value::String(lua.create_string(link)?),
                Value::Integer(i64::from(it.item_id)),
            ]))
        })?,
    )?;

    // GetInboxItemLink(messageIndex[, attachmentIndex]): upstream returns the *basic* itemID-only
    // link here, deliberately ignoring the per-instance enchant/suffix fields even though a modern
    // client stores them — so a basic link is the correct shape, not a fallback. benilla's inbox
    // rows carry `item_id` and `item_name` but no link string (the app pushes links for bag, bank
    // and cursor items, not inbox ones), so this builds the basic form from those two. Nil until
    // the item's name has arrived, since a link with no name is not one.
    // GetInboxItemID(index) → the item id behind the row, or nil. Beyond 1.12, like `GetInventoryItemID`,
    // and the family pfUI's vendor-price line is keyed on: `modules/sellvalue.lua` hooks each
    // `Set*Item` tooltip verb and takes the row's **id**, never its link, then asks
    // `C_Item.GetItemSellPriceByID`. A missing getter answers nil and `AddVendorPrices` returns on
    // its first line. The id is also the earlier fact: it rides the packet, where
    // `GetInboxItemLink` needs the item's name to have arrived first.
    g.set(
        "GetInboxItemID",
        lua.create_function(|lua, index: usize| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let id = model
                .mail
                .as_ref()
                .and_then(|m| m.inbox.get(index.wrapping_sub(1)))
                .map(|r| r.item_id)
                .filter(|&id| id != 0);
            match id {
                Some(id) => Ok(Value::Integer(i64::from(id))),
                None => Ok(Value::Nil),
            }
        })?,
    )?;

    g.set(
        "GetInboxItemLink",
        lua.create_function(|lua, (index, attachment): (usize, Option<usize>)| {
            if !matches!(attachment, None | Some(1)) {
                return Ok(mlua::MultiValue::new());
            }
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let Some(r) = model
                .mail
                .as_ref()
                .and_then(|m| m.inbox.get(index.wrapping_sub(1)))
            else {
                return Ok(mlua::MultiValue::new());
            };
            let (Some(name), id) = (r.item_name.as_ref(), r.item_id) else {
                return Ok(mlua::MultiValue::new());
            };
            if id == 0 {
                return Ok(mlua::MultiValue::new());
            }
            let link = format!("|Hitem:{id}:0:0:0|h[{name}]|h");
            Ok(mlua::MultiValue::from_vec(vec![
                Value::String(lua.create_string(&link)?),
                Value::Integer(i64::from(id)),
            ]))
        })?,
    )?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::script::{
        ContainerSlot, ContainerState, ItemStatsHead, MailInboxRow, MailState, MerchantItem,
        MerchantState, UiScript,
    };
    use std::collections::HashMap;

    fn merchant() -> UiScript {
        let mut s = UiScript::new().unwrap();
        s.set_merchant(Some(MerchantState {
            items: vec![MerchantItem {
                name: Some("Refreshing Spring Water".into()),
                texture: Some("Interface\\Icons\\INV_Drink_14".into()),
                price: 25,
                quantity: 5,
                num_available: -1,
                item_id: 159,
                max_stack: Some(20),
                stats: Some(ItemStatsHead {
                    quality: 1,
                    ..Default::default()
                }),
                link: Some("|Hitem:159|h[Refreshing Spring Water]|h".into()),
            }],
            buyback: vec![MerchantItem {
                item_id: 4306,
                price: 100,
                quantity: 1,
                num_available: -1,
                ..Default::default()
            }],
            can_repair: false,
        }));
        s
    }

    /// The sweep says what it could not judge.
    ///
    /// `SellAllJunkItems` and `GetNumJunkItems` both gate on a **known** poor quality, and a
    /// carried slot's quality is `None` until its item template arrives. A grey sitting in such a
    /// slot is neither counted nor sold, which is what "not all grey items sell on the sell-junk
    /// button" looks like from the outside — so the sweep records the slots it skipped for that
    /// reason rather than leaving the next session to guess.
    #[test]
    fn the_junk_sweep_names_the_slots_whose_template_has_not_arrived() {
        let mut s = merchant();
        let slot = |item_id: u32, quality: Option<u32>| ContainerSlot {
            item_id,
            quality,
            ..Default::default()
        };
        let mut slots = HashMap::new();
        slots.insert(1, slot(4306, Some(0))); // a known grey: sells
        slots.insert(2, slot(1234, None)); // template in flight: invisible to the gate
        slots.insert(3, slot(5678, None));
        slots.insert(4, slot(858, Some(1))); // a known white: not junk, not reported
        s.set_container(
            0,
            Some(ContainerState {
                name: None,
                num_slots: 16,
                slots,
            }),
        );

        assert_eq!(
            s.eval::<i64>("return C_MerchantFrame.GetNumJunkItems()")
                .unwrap(),
            1,
            "only the slot whose quality is known counts"
        );
        s.run("C_MerchantFrame.SellAllJunkItems()").unwrap();

        let warnings = s.take_warnings().join("\n");
        assert!(
            warnings.contains("2 carried slot(s) have no item template yet"),
            "the sweep must say how many it could not judge: {warnings}"
        );
        assert!(
            warnings.contains("item 1234") && warnings.contains("item 5678"),
            "…and name them, so the next log answers which items they were: {warnings}"
        );
        assert!(
            !warnings.contains("item 858"),
            "a slot with a known quality is not in doubt: {warnings}"
        );
    }

    /// **The count is the gate, and it has to speak for itself.**
    ///
    /// pfUI's Sell Grey Items button is `if C_MerchantFrame.GetNumJunkItems() <= 0 then return
    /// end` and only then `SellAllJunkItems` (`modules/autovendor.lua`). So on the one path grom
    /// actually clicks, a zero count means the sweep never runs — and a diagnostic that lived only
    /// in the sweep could not be reached. His report came back with an empty log for exactly that
    /// reason.
    ///
    /// A truthful zero stays silent. A zero with occupied slots whose quality has not resolved
    /// says so, and names them.
    #[test]
    fn a_zero_junk_count_says_whether_it_is_truthful() {
        let slot = |item_id: u32, quality: Option<u32>| ContainerSlot {
            item_id,
            quality,
            ..Default::default()
        };
        let seat = |s: &mut crate::script::UiScript, rows: Vec<(u32, ContainerSlot)>| {
            let mut slots = HashMap::new();
            for (k, v) in rows {
                slots.insert(k, v);
            }
            s.set_container(
                0,
                Some(ContainerState {
                    name: None,
                    num_slots: 16,
                    slots,
                }),
            );
        };

        // Nothing grey, nothing in doubt: silence.
        let mut s = merchant();
        seat(
            &mut s,
            vec![(1, slot(858, Some(1))), (2, slot(859, Some(2)))],
        );
        assert_eq!(
            s.eval::<i64>("return C_MerchantFrame.GetNumJunkItems()")
                .unwrap(),
            0
        );
        assert!(
            s.take_warnings().is_empty(),
            "a bag of knowns with no greys is a truthful zero and must not be narrated"
        );

        // Nothing grey *that it can see*, and two slots it cannot judge: it says so.
        let mut s = merchant();
        seat(&mut s, vec![(1, slot(1234, None)), (2, slot(5678, None))]);
        assert_eq!(
            s.eval::<i64>("return C_MerchantFrame.GetNumJunkItems()")
                .unwrap(),
            0,
            "an unresolved slot cannot be counted as junk"
        );
        let warnings = s.take_warnings().join("\n");
        assert!(
            warnings.contains("GetNumJunkItems answered 0 of 2 occupied carried slot(s)"),
            "the gate must say the zero was not necessarily truthful: {warnings}"
        );
        assert!(
            warnings.contains("item 1234") && warnings.contains("item 5678"),
            "…and name the slots, so the next log answers which items they were: {warnings}"
        );
    }

    #[test]
    fn merchant_item_info_is_a_named_table_over_the_stock_row() {
        let s = merchant();
        assert_eq!(
            s.eval::<String>("return C_MerchantFrame.GetItemInfo(1).name")
                .unwrap(),
            "Refreshing Spring Water"
        );
        assert_eq!(
            s.eval::<i64>("return C_MerchantFrame.GetItemInfo(1).price")
                .unwrap(),
            25
        );
        assert_eq!(
            s.eval::<i64>("return C_MerchantFrame.GetItemInfo(1).itemID")
                .unwrap(),
            159
        );
        assert_eq!(
            s.eval::<i64>("return C_MerchantFrame.GetItemInfo(1).numAvailable")
                .unwrap(),
            -1,
            "-1 is unlimited stock, as the wire's 0xFFFFFFFF means"
        );
        assert!(!s
            .eval::<bool>("return C_MerchantFrame.GetItemInfo(1).extendedCost")
            .unwrap());
        assert_eq!(
            s.eval::<Option<String>>("return C_MerchantFrame.GetItemInfo(9)")
                .unwrap(),
            None
        );
    }

    #[test]
    fn buyback_item_id_closes_the_stock_gap() {
        let s = merchant();
        assert_eq!(
            s.eval::<i64>("return C_MerchantFrame.GetBuybackItemID(1)")
                .unwrap(),
            4306
        );
        assert_eq!(
            s.eval::<Option<i64>>("return C_MerchantFrame.GetBuybackItemID(5)")
                .unwrap(),
            None
        );
    }

    #[test]
    fn junk_count_is_grey_stacks_in_the_carried_bags() {
        let mut s = merchant();
        let slot = |item_id: u32, quality: u32| ContainerSlot {
            item_id,
            count: 1,
            quality: Some(quality),
            ..Default::default()
        };
        s.set_container(
            0,
            Some(ContainerState {
                name: Some("Backpack".into()),
                num_slots: 16,
                slots: HashMap::from([
                    (1, slot(100, 0)), // junk
                    (2, slot(101, 2)), // uncommon
                    (3, slot(102, 0)), // junk
                ]),
            }),
        );
        assert_eq!(
            s.eval::<i64>("return C_MerchantFrame.GetNumJunkItems()")
                .unwrap(),
            2
        );
        // `IsSellAllJunkEnabled` gates the *stock* later-client vendor button, which this
        // client does not draw; the sale itself is built regardless (below).
        assert!(!s
            .eval::<bool>("return C_MerchantFrame.IsSellAllJunkEnabled()")
            .unwrap());
        assert!(!s
            .eval::<bool>("return C_MerchantFrame.IsMerchantItemRefundable(1)")
            .unwrap());
    }

    /// Three slots in a bag, so the junk and the keepers are told apart by *slot*, not by count.
    fn bag_with_junk() -> UiScript {
        let mut s = merchant();
        let slot = |item_id: u32, quality: u32| ContainerSlot {
            item_id,
            count: 1,
            quality: Some(quality),
            ..Default::default()
        };
        s.set_container(
            0,
            Some(ContainerState {
                name: Some("Backpack".into()),
                num_slots: 16,
                slots: HashMap::from([
                    (1, slot(100, 0)), // junk
                    (2, slot(101, 2)), // uncommon — must survive
                    (3, slot(102, 0)), // junk
                ]),
            }),
        );
        s
    }

    /// The button pfUI draws: it enables itself off `GetNumJunkItems` and then calls this, so
    /// the two have to name the same set or it sells something it did not promise.
    #[test]
    fn selling_all_junk_queues_every_grey_slot_and_only_those() {
        let mut s = bag_with_junk();
        s.run("C_MerchantFrame.SellAllJunkItems()").unwrap();
        let mut queued = s.take_merchant_junk_sells();
        queued.sort_unstable();
        assert_eq!(
            queued,
            vec![(0, 1), (0, 3)],
            "the uncommon in slot 2 is not junk and must not be queued"
        );
        assert_eq!(
            queued.len() as i64,
            2,
            "and the batch is exactly what GetNumJunkItems counted"
        );
    }

    /// The slot numbers are the Lua-facing 1-based ones, the same keys `GetContainerItemInfo`
    /// takes — the app's sell path subtracts the one to reach the wire slot, so an off-by-one
    /// here would sell the player's *neighbouring* item, silently and unrecoverably.
    #[test]
    fn the_queued_slots_are_the_ones_the_container_api_answers_for() {
        let mut s = bag_with_junk();
        s.run("C_MerchantFrame.SellAllJunkItems()").unwrap();
        for (bag, slot) in s.take_merchant_junk_sells() {
            let quality = s
                .eval::<Option<i64>>(&format!(
                    "local _,_,_,q = GetContainerItemInfo({bag}, {slot}) return q"
                ))
                .unwrap();
            assert_eq!(
                quality,
                Some(0),
                "({bag}, {slot}) must read back as grey through the same slot numbering"
            );
        }
    }

    /// An empty-handed call queues nothing rather than a batch of no-ops.
    #[test]
    fn selling_all_junk_with_no_junk_queues_nothing() {
        let mut s = merchant();
        s.run("C_MerchantFrame.SellAllJunkItems()").unwrap();
        assert!(s.take_merchant_junk_sells().is_empty());
    }

    /// Draining is what hands the batch to the app; a second drain must not re-sell it.
    #[test]
    fn the_queue_empties_when_it_is_drained() {
        let mut s = bag_with_junk();
        s.run("C_MerchantFrame.SellAllJunkItems()").unwrap();
        assert_eq!(s.take_merchant_junk_sells().len(), 2);
        assert!(
            s.take_merchant_junk_sells().is_empty(),
            "a drained batch must not be sold twice"
        );
    }

    #[test]
    fn inbox_item_link_builds_the_basic_form_and_reports_the_id() {
        let mut s = UiScript::new().unwrap();
        s.set_mail(Some(MailState {
            inbox: vec![
                MailInboxRow {
                    subject: "A parcel".into(),
                    item_id: 2589,
                    item_name: Some("Linen Cloth".into()),
                    item_count: 5,
                    ..Default::default()
                },
                MailInboxRow {
                    subject: "Nothing enclosed".into(),
                    ..Default::default()
                },
            ],
        }));
        assert_eq!(
            s.eval::<String>("return GetInboxItemLink(1)").unwrap(),
            "|Hitem:2589:0:0:0|h[Linen Cloth]|h"
        );
        assert_eq!(
            s.eval::<i64>("local _,id = GetInboxItemLink(1) return id")
                .unwrap(),
            2589,
            "the id rides along, saving the caller a string.match"
        );
        assert_eq!(
            s.eval::<i64>("return select('#', GetInboxItemLink(2))")
                .unwrap_or(0),
            0,
            "a message with no attachment answers nothing"
        );
        assert_eq!(
            s.eval::<i64>("return select('#', GetInboxItemLink(1, 2))")
                .unwrap_or(0),
            0,
            "1.12 mail holds one attachment, so index 2 answers nothing"
        );
    }

    #[test]
    fn send_mail_item_link_reads_the_attached_cursor_item() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>("return select('#', GetSendMailItemLink())")
                .unwrap_or(0),
            0,
            "nothing attached answers nothing"
        );
    }
}

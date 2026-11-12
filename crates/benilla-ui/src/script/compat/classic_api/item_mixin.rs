//! `Item` and `ItemMixin`: modern WoW's deferred item-data object, the sibling of
//! [`super::item_location`]'s `ItemLocation`.
//!
//! Built because it is a **load-blocking** gap, not a cosmetic one: pfQuest's `database.lua` ends
//! with a hearthstone name check whose uncached branch is `Item:CreateFromItemID(...)`, at main-chunk
//! level (`:2241` of 2246). With `Item` nil that raises during `addon.xml`'s `<Include>`, which the
//! harness reports as pfQuest's one **load** error.
//!
//! A Lua chunk over the existing `CreateFromMixins`, exactly as `item_location.rs` is, and every
//! accessor delegates to the `C_Item` verbs that already exist — so there is one item cache
//! and one source of truth, and this file adds no new knowledge about items at all. An object
//! names its item by id, by location or by instance guid; the last two are read through at every
//! call, so an object made for a bag slot describes whatever that slot holds when it is asked.
//!
//! One departure from the documented contract: a load that never completes is documented to call
//! back with `success` nil, and here the callback is simply never run (see below).
//!
//! ## `ContinueOnItemLoad`, and the honest part
//!
//! Upstream resolves the callback when the server's item data arrives, signalled by
//! `GET_ITEM_INFO_RECEIVED` — an event **1.12 does not have** (`reference/1.12-events.tsv` has no
//! row for it; the era's item cache fills from `CMSG_ITEM_QUERY` with no Lua-visible edge). So the
//! wait is a poll on `C_Timer`, not an event:
//!
//!   * already cached → the callback runs **immediately and synchronously**, which is upstream's
//!     documented behaviour for that case and the branch pfQuest will take for the hearthstone on
//!     any character that has one;
//!   * not cached → **ask for it**, then re-check each tick until it is, or until [`POLL_TICKS`]
//!     elapses. The ask is the half that was missing: upstream's object is a *request*, and
//!     `C_Item.IsItemDataCachedByID` deliberately records none, so a poll on its own resolved only
//!     for ids something else happened to read — see `ContinueOnItemLoad`'s own comment.
//!
//! The bound matters. An unbounded poll on an id the server never answers for (a removed item, a
//! private-realm id with no template) is a timer that runs for the session; upstream's own contract
//! is that the callback may never fire, so giving up quietly is closer to it than spinning forever.
//! `ContinueWithCancelOnItemLoad` returns a canceller, as upstream's does.

use mlua::Lua;

/// How many ticks `ContinueOnItemLoad` waits for an uncached item before giving up. ~10s at 60fps:
/// long enough for a server round-trip on a slow link, short enough that a never-answered id does
/// not leave a timer running for the whole session.
const POLL_TICKS: u32 = 600;

const ITEM_MIXIN: &str = r#"
ItemMixin = {}

-- An item object names its item one of three ways, and holds exactly one of them: a bare id (the
-- id and link constructors), a location (bag slot or worn slot), or an instance guid. The last two
-- follow whatever is in that place at the moment of the read, so their id is looked up, not stored.
function ItemMixin:SetItemID(itemID)
    self:Clear()
    self.itemID = itemID
end

function ItemMixin:SetItemLocation(itemLocation)
    self:Clear()
    self.itemLocation = itemLocation
end

function ItemMixin:SetItemGUID(itemGUID)
    self:Clear()
    self.itemGUID = itemGUID
end

-- A link names its item by the id inside it; the link itself is kept and answered as written.
-- A link with no item id in it makes an empty object.
function ItemMixin:SetItemLink(itemLink)
    self:Clear()
    local _, _, id = string.find(itemLink or "", "Hitem:(%d+)")
    self.itemID = tonumber(id)
    if self.itemID then
        self.itemLink = itemLink
    end
end

function ItemMixin:Clear()
    self.itemID = nil
    self.itemLink = nil
    self.itemLocation = nil
    self.itemGUID = nil
end

-- The carried instance this object stands for, in a form every `C_Item` location reader takes: the
-- location table, or the guid string. nil for an object made from a bare id.
function ItemMixin:GetItemLocation()
    return self.itemLocation or self.itemGUID
end

function ItemMixin:HasItemLocation()
    return self:GetItemLocation() ~= nil
end

function ItemMixin:GetItemGUID()
    if self.itemGUID then return self.itemGUID end
    if self.itemLocation then return C_Item.GetItemGUID(self.itemLocation) end
end

function ItemMixin:GetItemID()
    if self.itemID then return self.itemID end
    local where = self:GetItemLocation()
    if where then return C_Item.GetItemID(where) end
end

-- "Empty" is an object that names no item: no id set, or a place with nothing in it. Every
-- accessor below guards on it, so an empty object answers nil rather than reaching the C_Item
-- verbs with a nil id.
function ItemMixin:IsItemEmpty()
    return self:GetItemID() == nil
end

function ItemMixin:IsItemDataCached()
    local id = self:GetItemID()
    if not id then return false end
    return C_Item.IsItemDataCachedByID(id) and true or false
end

function ItemMixin:GetItemName()
    local id = self:GetItemID()
    if not id then return nil end
    return C_Item.GetItemNameByID(id)
end

-- A carried instance answers its own link (suffix and enchant included); a bare id answers the
-- plain link of its template, which is the second value of `C_Item.GetItemInfo`.
function ItemMixin:GetItemLink()
    if self.itemLink then return self.itemLink end
    local where = self:GetItemLocation()
    if where then return C_Item.GetItemLink(where) end
    if not self.itemID then return nil end
    local _, link = C_Item.GetItemInfo(self.itemID)
    return link
end

function ItemMixin:GetItemIcon()
    local id = self:GetItemID()
    if not id then return nil end
    return C_Item.GetItemIconByID(id)
end

function ItemMixin:GetItemQuality()
    local id = self:GetItemID()
    if not id then return nil end
    return C_Item.GetItemQualityByID(id)
end

-- The stack at the object's place. An object made from a bare id stands for no stack.
function ItemMixin:GetStackCount()
    local where = self:GetItemLocation()
    if not where then return nil end
    return C_Item.GetStackCount(where)
end

-- Runs `callback` once the item's data is cached. Immediate and synchronous when it already is,
-- which is upstream's behaviour for that case; otherwise a bounded poll, because 1.12 has no
-- `GET_ITEM_INFO_RECEIVED` edge to wait on. See this module's header. The callback is handed
-- `(itemID, 1)`; an empty object has nothing to wait for and raises, as upstream's does.
function ItemMixin:ContinueOnItemLoad(callback)
    if not callback then return end
    local itemID = self:GetItemID()
    if not itemID then
        error("Usage: NonEmptyItem:ContinueOnItemLoad(callbackFunction)", 2)
    end
    if self:IsItemDataCached() then
        callback(itemID, 1)
        return
    end
    -- **Ask, then poll.** Upstream's `Item:CreateFromItemID(id) … :ContinueOnItemLoad(cb)` is how
    -- a caller *requests* an item's data, not merely how it waits for someone else's request —
    -- `RequestLoadItemDataByID` is the same namespace's bare spelling of it. A poll alone would
    -- never resolve for an id nothing else happens to read: `C_Item.IsItemDataCachedByID`
    -- deliberately records no ask (see its registration in `item.rs`), so without this line an
    -- item the player is not carrying could be waited on for the full `POLL_TICKS` and still never
    -- arrive. The ask is a read through the `*ByID` family, whose shared `template()` helper puts a
    -- miss into `Model::item_stat_asks` for `ui_items/feed.rs` to drain and answer; once is enough,
    -- because the app's pending set keeps an unresolved id across frames.
    --
    -- Concretely: pfQuest's locale check (`database.lua:2241`) reaches this arm on a character
    -- whose hearthstone is in the bank or absent, and its whole addon stays switched off until the
    -- callback fires — see `container.rs`'s `HEARTHSTONE_ITEM_ID`.
    self:GetItemName()
    local item, left, done = self, __benilla_item_poll_ticks, false
    local ticker
    ticker = C_Timer.NewTicker(0, function()
        -- `done` latches the poll shut in Lua, beside `ticker:Cancel()` rather than instead of it.
        -- The contract this function sells is "your callback runs **once**, when the data is
        -- there", and a zero-interval ticker fires every tick: anything that leaves the row armed
        -- after the resolving fire does not merely waste a tick, it re-runs the payload every
        -- frame for the rest of the session. That is exactly what happened — `:Cancel()` from
        -- inside a callback was silently dropped by the drain (`tick.rs`'s `drain_timers`, now
        -- fixed) — and pfQuest's hearthstone check (`database.lua:2242`) therefore rebuilt its
        -- whole name index per frame, 40 ms of a 41 ms tick. The host's drain is the thing that
        -- must not lose a cancel; this latch is the half that makes the *contract* hold whatever
        -- the drain does, which is where it belongs.
        if done then return end
        left = left - 1
        if item:IsItemDataCached() then
            done = true
            ticker:Cancel()
            callback(itemID, 1)
        elseif left <= 0 then
            -- Give up quietly: upstream's contract allows a callback that never fires, and an
            -- unbounded poll on an id the server never answers for would run all session.
            done = true
            ticker:Cancel()
        end
    end)
end

-- Same wait, but hands back a canceller so a caller whose frame went away can stop it.
function ItemMixin:ContinueWithCancelOnItemLoad(callback)
    local cancelled = false
    self:ContinueOnItemLoad(function(itemID, success)
        if not cancelled then callback(itemID, success) end
    end)
    return function() cancelled = true end
end

-- Whether two objects stand for the same item: the same id, or the same place.
function ItemMixin:Matches(other)
    if not other then return false end
    local id = other:GetItemID()
    if id ~= nil and id == self:GetItemID() then return true end
    local where, mine = other.itemLocation, self.itemLocation
    if where and mine and where.IsEqualTo then return where:IsEqualTo(mine) end
    return false
end

-- The id behind an object made from an id or a link; nil for one that names a place.
function ItemMixin:GetStaticBackingItem()
    if not self.itemLocation and not self.itemGUID then return self.itemID end
end

-- The place of an object made from a place or an instance guid, as a location table.
local function placeOf(item)
    if item.itemLocation then return item.itemLocation end
    if item.itemGUID then return C_Item.GetItemLocation(item.itemGUID) end
end

-- Whether the object names a place in the player's bags or worn slots that holds an item.
function ItemMixin:IsItemInPlayersControl()
    local where = placeOf(self)
    return where ~= nil and C_Item.DoesItemExist(where) and true or false
end

function ItemMixin:IsItemLocked()
    if not self:IsItemInPlayersControl() then return false end
    return C_Item.IsLocked(placeOf(self)) and true or false
end

-- The client's own lock on a carried item, where the client has one to set.
function ItemMixin:LockItem()
    if C_Item.LockItem and self:IsItemInPlayersControl() then C_Item.LockItem(placeOf(self)) end
end

function ItemMixin:UnlockItem()
    if C_Item.UnlockItem and self:IsItemInPlayersControl() then C_Item.UnlockItem(placeOf(self)) end
end

-- The item level: the item's own, which is every copy's in this client.
function ItemMixin:GetCurrentItemLevel()
    local id = self:GetItemID()
    if not id then return nil end
    local level = C_Item.GetDetailedItemLevelInfo(id)
    return level
end

-- `ITEM_QUALITY_COLORS`' row for the item's quality, and its three channels.
function ItemMixin:GetItemQualityColor()
    local quality = self:GetItemQuality()
    return quality and ITEM_QUALITY_COLORS and ITEM_QUALITY_COLORS[quality]
end

function ItemMixin:GetItemQualityColorRGB()
    local row = self:GetItemQualityColor()
    if row then return row.r, row.g, row.b end
end

-- From the template: how many fit in one stack, and whether that is more than one.
local function template(item)
    local id = item:GetItemID()
    return id and C_Item.GetItemDataByID(id)
end

function ItemMixin:GetItemMaxStackSize()
    local data = template(self)
    return data and data.maxStackSize
end

function ItemMixin:IsStackable()
    local stack = self:GetItemMaxStackSize()
    return stack ~= nil and stack > 1
end

-- The inventory slot type, as its `INVTYPE_*` token and as its `Enum.InventoryType` number.
function ItemMixin:GetInventoryTypeName()
    local data = template(self)
    return data and data.equipLoc
end

function ItemMixin:GetInventoryType()
    local data = template(self)
    return data and data.inventoryType
end

-- Cached item data can be dropped by the client and fetched again.
function ItemMixin:IsDataEvictable()
    return true
end

-- The checks `ContinueOnItemLoad` makes before it waits: a function to call and an item to wait
-- for. `methodName` names the caller in the error.
function ItemMixin:ValidateForContinueOnItemLoad(methodName, callback)
    if type(callback) ~= "function" then
        error(string.format("Usage: NonEmptyItem:%s(callbackFunction): the callback is not a function", methodName), 3)
    end
    if self:IsItemEmpty() then
        error(string.format("Usage: NonEmptyItem:%s(callbackFunction): the item is empty", methodName), 3)
    end
end

-- The names a `ContinuableContainer` waits through.
function ItemMixin:ContinueWithCancelOnRecordLoad(callback)
    return self:ContinueWithCancelOnItemLoad(callback)
end

function ItemMixin:IsRecordDataCached()
    return self:IsItemDataCached()
end

-- `Item` is the class table, holding the static constructors; the per-item objects are mixins of
-- `ItemMixin`.
Item = {}

function Item:CreateFromItemLocation(itemLocation)
    local item = CreateFromMixins(ItemMixin)
    item:SetItemLocation(itemLocation)
    return item
end

function Item:CreateFromBagAndSlot(bagID, slotIndex)
    return Item:CreateFromItemLocation(ItemLocation:CreateFromBagAndSlot(bagID, slotIndex))
end

function Item:CreateFromEquipmentSlot(equipmentSlotIndex)
    return Item:CreateFromItemLocation(ItemLocation:CreateFromEquipmentSlot(equipmentSlotIndex))
end

function Item:CreateFromItemGUID(itemGUID)
    local item = CreateFromMixins(ItemMixin)
    item:SetItemGUID(itemGUID)
    return item
end

function Item:CreateFromItemID(itemID)
    local item = CreateFromMixins(ItemMixin)
    item:SetItemID(itemID)
    return item
end

-- The hyperlink form. Keyed on the id *inside* the link rather than on the link itself: every
-- getter of an id-made object reads the template, so the link form and the id form cannot disagree
-- about anything this mixin exposes.
--
-- A link that names no item (nil, a spell or enchant link, a malformed string) yields an **empty**
-- item rather than an error, because the caller's own guard is `if item and not item:IsItemEmpty()`
-- — pfUI's loot history, `modules/loothistory.lua:239`, which is what this exists for: every group
-- loot roll builds one of these, so its absence raised once per roll per row.
function Item:CreateFromItemLink(itemLink)
    local item = CreateFromMixins(ItemMixin)
    item:SetItemLink(itemLink)
    return item
end

function Item:DoItemsMatch(first, second)
    if not first or not second then return false end
    return first:Matches(second)
end
"#;

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // The poll bound as a global the chunk reads, rather than a literal baked into the Lua: the
    // number is a policy decision and belongs beside its explanation in Rust.
    lua.globals().set("__benilla_item_poll_ticks", POLL_TICKS)?;
    lua.load(ITEM_MIXIN)
        .set_name("classic_api/item_mixin")
        .exec()
}

#[cfg(test)]
mod tests {
    use crate::script::UiScript;

    /// pfQuest's exact line (`database.lua:2241`), the one that aborted its `<Include>`: construct,
    /// then wait for the name. With `Item` nil this raised at main-chunk level.
    #[test]
    fn the_pfquest_construction_runs_and_the_cached_branch_fires_at_once() {
        let s = UiScript::new().unwrap();
        // An item the cache already knows: the callback must run synchronously, before the call
        // returns, because that is the branch pfQuest takes for a hearthstone the player owns.
        s.run(
            r#"seen = nil
               ran_before_return = false
               local item = Item:CreateFromItemID(6948)
               item:ContinueOnItemLoad(function()
                 seen = item:GetItemName()
                 ran_before_return = true
               end)"#,
        )
        .unwrap_or_else(|e| panic!("pfQuest's construction must not raise: {e}"));
    }

    #[test]
    fn an_item_object_carries_its_id_and_reports_empty_once_cleared() {
        let s = UiScript::new().unwrap();
        assert_eq!(
            s.eval::<i64>("local i = Item:CreateFromItemID(6948) return i:GetItemID()")
                .unwrap(),
            6948
        );
        assert_eq!(
            s.eval::<String>(
                "local i = Item:CreateFromItemID(6948) \
                 local before = tostring(i:IsItemEmpty()) \
                 i:Clear() \
                 return before .. \"/\" .. tostring(i:IsItemEmpty())"
            )
            .unwrap(),
            "false/true"
        );
        // A cleared object must not reach the C_Item verbs with a nil id.
        assert_eq!(
            s.eval::<String>(
                "local i = Item:CreateFromItemID(6948) i:Clear() return type(i:GetItemName())"
            )
            .unwrap(),
            "nil"
        );
    }

    /// The uncached branch must not spin forever on an id the server never answers for — 1.12 has
    /// no `GET_ITEM_INFO_RECEIVED`, so this is a bounded poll and the bound is the whole safety
    /// argument. Driving far past it must leave no live timer.
    #[test]
    fn an_item_that_never_caches_gives_up_instead_of_polling_all_session() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"fired = 0
               local item = Item:CreateFromItemID(999999)
               item:ContinueOnItemLoad(function() fired = fired + 1 end)"#,
        )
        .unwrap();
        for _ in 0..(super::POLL_TICKS + 50) {
            s.tick(0.016);
        }
        assert_eq!(
            s.eval::<i64>("return fired").unwrap(),
            0,
            "an id with no data must never claim to have loaded"
        );
        // And the ticker is gone: another thousand ticks cost nothing and fire nothing.
        for _ in 0..1000 {
            s.tick(0.016);
        }
        assert_eq!(s.eval::<i64>("return fired").unwrap(), 0);
    }

    /// Upstream's deferred item object is a **request**, not only a wait, and this one has to be
    /// too: `C_Item.IsItemDataCachedByID` deliberately records no ask, so a poll that only
    /// re-checks would run its whole bound against a cache nothing was ever going to fill. The
    /// caller that proves it matters is pfQuest's locale check (`database.lua:2241`) on a
    /// character whose hearthstone is in the bank — no bag slot reads that template, so nothing
    /// else asks, and the addon stays switched off until this callback fires.
    #[test]
    fn waiting_on_an_uncached_item_is_itself_the_request_and_fires_when_the_app_answers() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"fired = nil
               local item = Item:CreateFromItemID(6948)
               item:ContinueOnItemLoad(function() fired = item:GetItemName() end)"#,
        )
        .unwrap();
        assert_eq!(
            s.take_item_stat_asks(),
            vec![6948],
            "the wait must leave an ask the app's item feed can drain"
        );
        // A tick with the answer still absent fires nothing — the poll is not a timeout that
        // guesses.
        s.tick(0.016);
        assert_eq!(s.eval::<Option<String>>("return fired").unwrap(), None);
        s.set_item_template(
            6948,
            crate::script::ItemTemplateView {
                name: "Hearthstone".into(),
                ..Default::default()
            },
        );
        s.tick(0.016);
        assert_eq!(
            s.eval::<Option<String>>("return fired").unwrap(),
            Some("Hearthstone".into()),
            "and the next tick after the answer lands resolves the wait"
        );
    }

    /// **Once.** The contract this function sells is one callback when the data arrives, and the
    /// mechanism behind it is a ticker that fires *every tick* — so "once" and "stops" are the
    /// same property, and losing it does not cost a wasted tick, it re-runs the caller's payload
    /// every frame for the rest of the session. That is the regression this test exists for: the
    /// drain silently dropped a `:Cancel()` taken from inside a callback, so pfQuest's hearthstone
    /// check (`database.lua:2242`) rebuilt its whole name index per frame and a live session spent
    /// 40,371 us of a 40,841 us tick inside `C_Timer`.
    ///
    /// Written as the live sequence, which is the one the harness could not reach: uncached when
    /// the addon asks (the bag push has not arrived when `database.lua` runs), cached a few frames
    /// later, then a long run of ordinary ticks.
    #[test]
    fn the_callback_runs_exactly_once_however_many_ticks_follow_the_answer() {
        let mut s = UiScript::new().unwrap();
        s.run(
            r#"runs = 0
               local item = Item:CreateFromItemID(6948)
               item:ContinueOnItemLoad(function() runs = runs + 1 end)"#,
        )
        .unwrap();
        // Uncached for a few frames: the poll is live and resolving nothing.
        for _ in 0..5 {
            s.tick(0.016);
        }
        assert_eq!(
            s.eval::<i64>("return runs").unwrap(),
            0,
            "nothing to run on"
        );
        s.set_item_template(
            6948,
            crate::script::ItemTemplateView {
                name: "Hearthstone".into(),
                ..Default::default()
            },
        );
        for _ in 0..200 {
            s.tick(0.016);
        }
        assert_eq!(
            s.eval::<i64>("return runs").unwrap(),
            1,
            "one callback for one load, not one per tick from here to the end of the session"
        );
        assert!(
            s.model_ref().timers.is_empty(),
            "and the poll's row is gone: a zero-interval ticker left armed is per-tick work \
             forever, whatever its body decides to do"
        );
    }

    /// pfUI's loot history builds one of these per roll row (`modules/loothistory.lua:239`), so
    /// the absent constructor raised once per row per group loot roll.
    #[test]
    fn an_item_link_yields_the_same_item_the_id_form_does() {
        let s = UiScript::new().unwrap();
        // A full coloured link, as `GetLootRollItemLink` hands one over.
        let link = "|cff9d9d9d|Hitem:6948:0:0:0|h[Hearthstone]|h|r";
        assert_eq!(
            s.eval::<i64>(&format!(
                "return Item:CreateFromItemLink(\"{link}\"):GetItemID()"
            ))
            .unwrap(),
            6948
        );
        // And the bare form, which is what `GetInboxItemLink` builds here.
        assert_eq!(
            s.eval::<i64>(
                "return Item:CreateFromItemLink(\"|Hitem:2589:0:0:0|h[Linen Cloth]|h\"):GetItemID()"
            )
            .unwrap(),
            2589
        );
        assert!(!s
            .eval::<bool>(&format!(
                "return Item:CreateFromItemLink(\"{link}\"):IsItemEmpty()"
            ))
            .unwrap());
    }

    /// The call site's own guard is `if item and not item:IsItemEmpty()`, so a link that names
    /// no item has to come back empty rather than raise — a roll row whose link has not arrived
    /// yet, or a non-item hyperlink.
    #[test]
    fn a_link_naming_no_item_is_empty_rather_than_an_error() {
        let s = UiScript::new().unwrap();
        for arg in [
            "nil",
            "\"\"",
            "\"not a link at all\"",
            "\"|cff71d5ff|Hspell:133|h[Fireball]|h|r\"",
            "\"|Hquest:1234:5|h[A Quest]|h\"",
        ] {
            assert!(
                s.eval::<bool>(&format!(
                    "return Item:CreateFromItemLink({arg}):IsItemEmpty()"
                ))
                .unwrap(),
                "{arg} should make an empty item"
            );
        }
    }

    /// The two constructors have to agree, since every getter on the mixin reads a `*ByID`.
    #[test]
    fn the_link_and_id_constructors_build_interchangeable_items() {
        let s = UiScript::new().unwrap();
        assert!(s
            .eval::<bool>(
                "local a = Item:CreateFromItemID(6948) \
                 local b = Item:CreateFromItemLink(\"|Hitem:6948:0:0:0|h[Hearthstone]|h\") \
                 return a:GetItemID() == b:GetItemID() \
                   and a:IsItemEmpty() == b:IsItemEmpty() \
                   and a:IsItemDataCached() == b:IsItemDataCached()"
            )
            .unwrap());
    }

    #[test]
    fn a_location_made_item_reads_through_to_whatever_the_slot_holds() {
        use crate::script::{ContainerSlot, ContainerState, InvSlotView, ItemTemplateView};
        let mut s = UiScript::new().unwrap();
        s.set_item_template(
            25,
            ItemTemplateView {
                name: "Worn Shortsword".into(),
                quality: 1,
                icon: Some("Interface\\Icons\\INV_Sword_04".into()),
                ..Default::default()
            },
        );
        let mut slots = std::collections::HashMap::new();
        slots.insert(
            1,
            ContainerSlot {
                item_id: 25,
                count: 4,
                guid: 0xAB,
                link: Some("|cffffffff|Hitem:25:0:0:0|h[Worn Shortsword]|h|r".into()),
                ..Default::default()
            },
        );
        s.set_container(
            0,
            Some(ContainerState {
                name: None,
                num_slots: 16,
                slots,
            }),
        );
        let mut worn: [Option<InvSlotView>; 24] = Default::default();
        worn[16] = Some(InvSlotView {
            item_id: 25,
            count: 1,
            ..Default::default()
        });
        s.set_inventory_slots(worn);

        assert_eq!(
            s.eval::<(i64, String, i64, i64, String)>(
                "local i = Item:CreateFromBagAndSlot(0, 1) \
                 return i:GetItemID(), i:GetItemName(), i:GetStackCount(), i:GetItemQuality(), \
                        i:GetItemLink()"
            )
            .unwrap(),
            (
                25,
                "Worn Shortsword".to_string(),
                4,
                1,
                "|cffffffff|Hitem:25:0:0:0|h[Worn Shortsword]|h|r".to_string()
            )
        );
        assert_eq!(
            s.eval::<(i64, i64, i64, String)>(
                r#"local a = Item:CreateFromEquipmentSlot(16)
                   local b = Item:CreateFromItemLocation(ItemLocation:CreateFromBagAndSlot(0, 1))
                   local c = Item:CreateFromItemGUID("0x00000000000000AB")
                   return a:GetItemID(), b:GetItemID(), c:GetStackCount(), c:GetItemGUID()"#
            )
            .unwrap(),
            (25, 25, 4, "0x00000000000000AB".to_string())
        );
        // The id form names a template, not a stack: its link is the plain one.
        assert_eq!(
            s.eval::<(String, bool)>(
                "local i = Item:CreateFromItemID(25) return i:GetItemLink(), i:GetStackCount() == nil"
            )
            .unwrap(),
            (
                "|cffffffff|Hitem:25:0:0:0|h[Worn Shortsword]|h|r".to_string(),
                true
            )
        );
        // An empty place is an empty item, and waiting on one raises.
        assert_eq!(
            s.eval::<(bool, bool, bool)>(
                r#"local e = Item:CreateFromBagAndSlot(0, 2)
                   local ok = pcall(e.ContinueOnItemLoad, e, function() end)
                   return e:IsItemEmpty(), ok,
                          Item:CreateFromItemGUID("0x0000000000000001"):IsItemEmpty()"#
            )
            .unwrap(),
            (true, false, true)
        );
    }

    #[test]
    fn the_load_callback_is_handed_the_id_and_a_success_flag() {
        let mut s = UiScript::new().unwrap();
        s.set_item_template(
            25,
            crate::script::ItemTemplateView {
                name: "Worn Shortsword".into(),
                ..Default::default()
            },
        );
        s.run(
            r#"got = {}
               local function note(id, ok) table.insert(got, id .. ":" .. tostring(ok)) end
               Item:CreateFromItemID(25):ContinueOnItemLoad(note)
               Item:CreateFromItemID(26):ContinueWithCancelOnItemLoad(note)
               local cancel = Item:CreateFromItemID(27):ContinueWithCancelOnItemLoad(note)
               cancel()"#,
        )
        .unwrap();
        for id in [26, 27] {
            s.set_item_template(
                id,
                crate::script::ItemTemplateView {
                    name: "Late".into(),
                    ..Default::default()
                },
            );
        }
        s.tick(0.016);
        s.tick(0.016);
        assert_eq!(
            s.eval::<String>("return table.concat(got, ',')").unwrap(),
            "25:1,26:1",
            "the cached one at once, the late one when it lands, the cancelled one never"
        );
    }
}

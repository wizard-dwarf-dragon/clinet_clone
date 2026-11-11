-- Quest-log and reputation-pane conveniences over the stock verbs.

-- The ready-to-turn-in text, which for these quests is the objectives paragraph. Nothing for a
-- header row, an index outside the log, or a quest whose text has not arrived.
function GetQuestLogCompletionText(index)
    index = tonumber(index) or GetQuestLogSelection()
    if not index or index < 1 then return end
    local questID = C_QuestLog.GetQuestIDForLogIndex(index)
    if not questID or questID == 0 then return end
    local details = C_QuestLog.GetQuestDetails(questID)
    if type(details) ~= "table" then return end
    local text = details.objectives
    if type(text) ~= "string" or text == "" then return end
    return text
end

-- Applies `act` to every header whose collapsed state is not `wanted`. The list is re-read after
-- each change, since a header opening or closing renumbers every row below it.
local function EachHeader(wanted, act)
    for _ = 1, 64 do
        local changed = false
        for i = GetNumFactions(), 1, -1 do
            local _, _, _, _, _, _, _, _, isHeader, isCollapsed = GetFactionInfo(i)
            if isHeader and (isCollapsed and true or false) ~= wanted then
                act(i)
                changed = true
                break
            end
        end
        if not changed then return end
    end
end

function ExpandAllFactionHeaders()
    EachHeader(false, ExpandFactionHeader)
end

function CollapseAllFactionHeaders()
    EachHeader(true, CollapseFactionHeader)
end

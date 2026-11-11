-- The player's own away flags as booleans, the friend toggle, and the gossip counts.

function IsChatAFK()
    return UnitIsAFK("player") and true or false
end

function IsChatDND()
    return UnitIsDND("player") and true or false
end

-- Removes the named friend when the name is on the list (case aside), else adds it. The note a
-- caller passes is dropped: this client keeps no friend notes.
function AddOrRemoveFriend(name, notes)
    if type(name) ~= "string" then return end
    local want = string.lower(name)
    for i = 1, GetNumFriends() do
        local friend = GetFriendInfo(i)
        if type(friend) == "string" and string.lower(friend) == want then
            RemoveFriend(friend)
            return
        end
    end
    AddFriend(name)
end

-- Each is the length of the list its stock sibling returns.
function GetNumGossipOptions()
    return C_GossipInfo.GetNumOptions() or 0
end

function GetNumGossipAvailableQuests()
    return C_GossipInfo.GetNumAvailableQuests() or 0
end

function GetNumGossipActiveQuests()
    return C_GossipInfo.GetNumActiveQuests() or 0
end

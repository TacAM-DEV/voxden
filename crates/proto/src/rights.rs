//! The rights VoxDen acts on. Structure and names are those of TeamSpeak 3, so a server
//! can be moved over without translating anything; names starting with `b_` are on or
//! off, names starting with `i_` are numbers. An action against somebody or something
//! needs at least the power the target asks for (`needed`).

/// Name and what it allows, in the order in which the client shows them.
pub const KNOWN: &[(&str, &str)] = &[
    ("b_channel_join_permanent", "Join permanent channels"),
    ("b_channel_join_temporary", "Join temporary channels"),
    ("i_channel_join_power", "Power to join channels"),
    (
        "i_channel_needed_join_power",
        "Power needed to join the channel",
    ),
    (
        "b_channel_join_ignore_password",
        "Join channels without their password",
    ),
    (
        "b_channel_join_ignore_maxclients",
        "Join channels that are full",
    ),
    ("i_client_talk_power", "Power to talk"),
    (
        "i_client_needed_talk_power",
        "Power needed to talk in the channel",
    ),
    (
        "b_channel_create_temporary",
        "Create channels that vanish when empty",
    ),
    ("b_channel_create_permanent", "Create permanent channels"),
    ("b_channel_create_child", "Create channels inside of others"),
    (
        "b_channel_create_with_password",
        "Create channels with a password",
    ),
    (
        "b_channel_create_with_topic",
        "Create channels with a topic",
    ),
    (
        "b_channel_create_with_description",
        "Create channels with a description",
    ),
    (
        "b_channel_create_with_maxclients",
        "Create channels with a user limit",
    ),
    (
        "b_channel_create_with_needed_talk_power",
        "Create channels where talking needs power",
    ),
    ("b_channel_modify_name", "Rename channels"),
    ("b_channel_modify_topic", "Change the topic of channels"),
    (
        "b_channel_modify_description",
        "Change the description of channels",
    ),
    (
        "b_channel_modify_password",
        "Change the password of channels",
    ),
    (
        "b_channel_modify_maxclients",
        "Change the user limit of channels",
    ),
    (
        "b_channel_modify_needed_talk_power",
        "Change the power needed to talk",
    ),
    ("b_channel_modify_parent", "Move channels into others"),
    ("b_channel_modify_sortorder", "Change the order of channels"),
    ("b_channel_modify_make_permanent", "Make channels permanent"),
    ("b_channel_modify_make_temporary", "Make channels temporary"),
    (
        "b_channel_modify_make_default",
        "Choose the channel new users start in",
    ),
    ("i_channel_modify_power", "Power to change channels"),
    (
        "i_channel_needed_modify_power",
        "Power needed to change the channel",
    ),
    ("b_channel_delete_temporary", "Delete temporary channels"),
    ("b_channel_delete_permanent", "Delete permanent channels"),
    (
        "b_channel_delete_flag_force",
        "Delete channels with users in them",
    ),
    ("i_channel_delete_power", "Power to delete channels"),
    (
        "i_channel_needed_delete_power",
        "Power needed to delete the channel",
    ),
    (
        "b_client_channel_textmessage_send",
        "Write messages to the channel",
    ),
    (
        "b_client_server_textmessage_send",
        "Write messages to the whole server",
    ),
    (
        "i_client_private_textmessage_power",
        "Power to write to single users (-1: to nobody)",
    ),
    (
        "i_client_needed_private_textmessage_power",
        "Power needed to write to this user",
    ),
    ("i_client_poke_power", "Power to poke users (-1: nobody)"),
    (
        "i_client_needed_poke_power",
        "Power needed to poke this user",
    ),
    (
        "i_client_max_avatar_filesize",
        "Largest profile picture in bytes (0: none, -1: no limit)",
    ),
    (
        "b_client_avatar_delete_other",
        "Remove the profile pictures of others",
    ),
    ("b_client_info_view", "See the connection details of others"),
    (
        "b_client_remoteaddress_view",
        "See the IP addresses of others",
    ),
    ("i_client_move_power", "Power to move users"),
    (
        "i_client_needed_move_power",
        "Power needed to move this user",
    ),
    (
        "i_client_kick_from_channel_power",
        "Power to kick users out of the channel",
    ),
    (
        "i_client_needed_kick_from_channel_power",
        "Power needed to kick this user out of the channel",
    ),
    (
        "i_client_kick_from_server_power",
        "Power to kick users from the server",
    ),
    (
        "i_client_needed_kick_from_server_power",
        "Power needed to kick this user from the server",
    ),
    ("i_client_mute_power", "Power to mute users for everybody"),
    (
        "i_client_needed_mute_power",
        "Power needed to mute this user for everybody",
    ),
    ("b_client_ban_create", "Ban users"),
    ("i_client_ban_power", "Power to ban users"),
    ("i_client_needed_ban_power", "Power needed to ban this user"),
    (
        "i_client_ban_max_bantime",
        "Longest ban in seconds (-1: no limit)",
    ),
    ("b_client_ban_list", "See the bans"),
    ("b_client_ban_delete", "Lift bans"),
    ("b_client_ignore_bans", "Connect in spite of a ban"),
    (
        "b_virtualserver_join_ignore_password",
        "Connect without the server password",
    ),
    ("i_group_member_add_power", "Power to put users into groups"),
    (
        "i_group_needed_member_add_power",
        "Power needed to put users into this group",
    ),
    (
        "i_group_member_remove_power",
        "Power to take users out of groups",
    ),
    (
        "i_group_needed_member_remove_power",
        "Power needed to take users out of this group",
    ),
    (
        "b_virtualserver_token_add",
        "Create keys that put users into groups",
    ),
    ("b_virtualserver_servergroup_create", "Create server groups"),
    ("b_virtualserver_servergroup_delete", "Delete server groups"),
    (
        "b_virtualserver_channelgroup_create",
        "Create channel groups",
    ),
    (
        "b_virtualserver_channelgroup_delete",
        "Delete channel groups",
    ),
    ("i_group_modify_power", "Power to change groups"),
    (
        "i_group_needed_modify_power",
        "Power needed to change this group",
    ),
    (
        "i_group_sort_id",
        "Order of the group among others, lower comes first",
    ),
    ("i_icon_id", "Icon of the group"),
    (
        "i_group_show_name_in_tree",
        "Name of the group by the nickname (0: no, 1: before, 2: after)",
    ),
    ("b_icon_manage", "Add and remove icons for groups"),
    ("i_max_icon_filesize", "Largest icon in bytes"),
    (
        "b_virtualserver_modify_hostbanner",
        "Change the picture of the server",
    ),
    (
        "b_virtualserver_servergroup_permission_list",
        "See the rights of server groups",
    ),
    (
        "b_virtualserver_channelgroup_permission_list",
        "See the rights of channel groups",
    ),
    (
        "b_virtualserver_channel_permission_list",
        "See the rights of channels",
    ),
    (
        "b_virtualserver_client_permission_list",
        "See the rights of single users",
    ),
    ("i_permission_modify_power", "Power to change rights"),
    (
        "i_channel_permission_modify_power",
        "Power to change the rights of channels",
    ),
    (
        "i_channel_needed_permission_modify_power",
        "Power needed to change the rights of the channel",
    ),
    (
        "i_client_permission_modify_power",
        "Power to change the rights and groups of users",
    ),
    (
        "i_client_needed_permission_modify_power",
        "Power needed to change the rights and groups of this user",
    ),
    (
        "b_client_skip_channelgroup_permissions",
        "Channel groups change nothing for this user",
    ),
    (
        "b_channel_group_inheritance_end",
        "Channel groups of the channels above do not count here",
    ),
    ("b_api_token_manage", "Create and revoke tokens for the API"),
    (
        "b_api_channel_textmessage_read",
        "Read messages in channels over the API",
    ),
];

/// Rights of VoxDen itself, which TeamSpeak 3 does not have.
pub const OWN: [&str; 4] = [
    "i_client_mute_power",
    "i_client_needed_mute_power",
    "b_api_token_manage",
    "b_api_channel_textmessage_read",
];

const GRANT: &str = "i_needed_modify_power_";

/// What a group looks like, not what its members may do.
pub const LOOKS: [&str; 3] = ["i_group_sort_id", "i_icon_id", "i_group_show_name_in_tree"];

pub fn is_switch(name: &str) -> bool {
    name.starts_with("b_")
}

pub fn is_grant(name: &str) -> bool {
    name.starts_with(GRANT)
}

/// The right that says who may hand out `name`.
pub fn grant_of(name: &str) -> String {
    if is_grant(name) {
        return name.into();
    }
    let bare = name.strip_prefix("b_").or(name.strip_prefix("i_"));
    format!("{GRANT}{}", bare.unwrap_or(name))
}

/// Whether VoxDen does something with it, itself or as a grant.
pub fn is_known(name: &str) -> bool {
    KNOWN
        .iter()
        .any(|(k, _)| *k == name || (is_grant(name) && k[2..] == name[GRANT.len()..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(
            grant_of("b_client_ban_create"),
            "i_needed_modify_power_client_ban_create"
        );
        let grant = grant_of("i_client_ban_power");
        assert_eq!(grant_of(&grant), grant);
        assert!(is_known(&grant));
        assert!(!is_known("b_client_use_channel_commander"));
        assert!(!is_known(
            "i_needed_modify_power_client_use_channel_commander"
        ));
        assert!(KNOWN
            .iter()
            .all(|(n, _)| n.starts_with("b_") || n.starts_with("i_")));
        let mut all: Vec<_> = KNOWN.iter().map(|(n, _)| n).collect();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), KNOWN.len());
    }
}

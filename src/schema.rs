// Copyright (C) 2017  ParadoxSpiral
// Copyright (C) 2025  davic
//
// This file is part of enju.
//
// Enju is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// Enju is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with Enju.  If not, see <http://www.gnu.org/licenses/>.

table! {
    aotw_entries (server_addr, channel, nick) {
        server_addr -> Text,
        channel -> Text,
        nick -> Text,
        text -> Text,
    }
}

table! {
    aotw_state (server_addr, channel) {
        server_addr -> Text,
        channel -> Text,
        current_nick -> Nullable<Text>,
        current_text -> Nullable<Text>,
        last_rotation -> Text,
    }
}

table! {
    motw_entries (server_addr, channel, nick) {
        server_addr -> Text,
        channel -> Text,
        nick -> Text,
        text -> Text,
    }
}

table! {
    motw_state (server_addr, channel) {
        server_addr -> Text,
        channel -> Text,
        current_nick -> Nullable<Text>,
        current_text -> Nullable<Text>,
        last_rotation -> Text,
    }
}

table! {
    hotw_entries (server_addr, channel, nick) {
        server_addr -> Text,
        channel -> Text,
        nick -> Text,
        text -> Text,
    }
}

table! {
    hotw_state (server_addr, channel) {
        server_addr -> Text,
        channel -> Text,
        current_nick -> Nullable<Text>,
        current_text -> Nullable<Text>,
        last_rotation -> Text,
    }
}

table! {
    geocode_cache (location) {
        location -> Text,
        latitude -> Float,
        longitude -> Float,
        reverse_location -> Text,
    }
}

table! {
    location_cache (server, nick) {
        server -> Text,
        nick -> Text,
        location -> Text,
    }
}

table! {
    pending_tells (date, message) {
        date -> Text,
        server_addr -> Text,
        channel -> Nullable<Text>,
        source_nick -> Text,
        target_nick -> Text,
        message -> Text,
    }
}

table! {
    seen_users (server_addr, channel, nick) {
        server_addr -> Text,
        channel -> Text,
        nick -> Text,
        message -> Text,
        time -> Text,
    }
}

table! {
    quotes (id) {
        id -> Integer,
        server_addr -> Text,
        channel -> Text,
        nick -> Text,
        quote -> Text,
        created_at -> Nullable<Text>,
        added_by -> Nullable<Text>,
    }
}

table! {
    listenbrainz_cache (server, nick) {
        server -> Text,
        nick -> Text,
        listenbrainz_user -> Text,
    }
}

table! {
    admins (id) {
        id -> Integer,
        server_addr -> Text,
        channel -> Text,
        account -> Nullable<Text>,
        hostmask -> Nullable<Text>,
        level -> Text,
        added_at -> Text,
        added_by -> Text,
    }
}

table! {
    ban_entries (id) {
        id -> Integer,
        server_addr -> Text,
        channel -> Text,
        kind -> Text,
        mask -> Text,
        oper -> Text,
        begin_at -> Text,
        end_at -> Nullable<Text>,
        removed_at -> Nullable<Text>,
        removed_by -> Nullable<Text>,
    }
}

table! {
    ban_comments (id) {
        id -> Integer,
        ban_id -> Integer,
        oper -> Text,
        comment -> Text,
        at -> Text,
    }
}

table! {
    ban_nicks (id) {
        id -> Integer,
        ban_id -> Integer,
        full_mask -> Text,
        log -> Nullable<Text>,
    }
}

table! {
    protection_log (id) {
        id -> Integer,
        server_addr -> Text,
        channel -> Text,
        nick -> Text,
        hostmask -> Nullable<Text>,
        protection_type -> Text,
        message -> Nullable<Text>,
        at -> Text,
    }
}

table! {
    user_sessions (id) {
        id -> Integer,
        server_addr -> Text,
        nick -> Text,
        account -> Nullable<Text>,
        hostmask -> Nullable<Text>,
        realname -> Nullable<Text>,
        updated_at -> Text,
    }
}

allow_tables_to_appear_in_same_query!(
    aotw_entries,
    aotw_state,
    motw_entries,
    motw_state,
    hotw_entries,
    hotw_state,
    geocode_cache,
    location_cache,
    pending_tells,
    seen_users,
    quotes,
    listenbrainz_cache,
    admins,
    ban_entries,
    ban_comments,
    ban_nicks,
    protection_log,
    user_sessions,
);

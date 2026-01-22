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

use super::schema::*;

#[derive(Debug, Queryable)]
pub struct AotwEntry {
    pub server_addr: String,
    pub channel: String,
    pub nick: String,
    pub text: String,
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = aotw_entries)]
pub struct NewAotwEntry<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub nick: &'a str,
    pub text: &'a str,
}

#[derive(Debug, Queryable)]
pub struct AotwState {
    pub server_addr: String,
    pub channel: String,
    pub current_nick: Option<String>,
    pub current_text: Option<String>,
    pub last_rotation: String,
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = aotw_state)]
pub struct NewAotwState<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub current_nick: Option<&'a str>,
    pub current_text: Option<&'a str>,
    pub last_rotation: &'a str,
}

#[derive(Debug, Queryable)]
pub struct MotwEntry {
    pub server_addr: String,
    pub channel: String,
    pub nick: String,
    pub text: String,
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = motw_entries)]
pub struct NewMotwEntry<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub nick: &'a str,
    pub text: &'a str,
}

#[derive(Debug, Queryable)]
pub struct MotwState {
    pub server_addr: String,
    pub channel: String,
    pub current_nick: Option<String>,
    pub current_text: Option<String>,
    pub last_rotation: String,
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = motw_state)]
pub struct NewMotwState<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub current_nick: Option<&'a str>,
    pub current_text: Option<&'a str>,
    pub last_rotation: &'a str,
}

#[derive(Debug, Queryable)]
pub struct HotwEntry {
    pub server_addr: String,
    pub channel: String,
    pub nick: String,
    pub text: String,
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = hotw_entries)]
pub struct NewHotwEntry<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub nick: &'a str,
    pub text: &'a str,
}

#[derive(Debug, Queryable)]
pub struct HotwState {
    pub server_addr: String,
    pub channel: String,
    pub current_nick: Option<String>,
    pub current_text: Option<String>,
    pub last_rotation: String,
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = hotw_state)]
pub struct NewHotwState<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub current_nick: Option<&'a str>,
    pub current_text: Option<&'a str>,
    pub last_rotation: &'a str,
}

#[derive(Debug, Queryable)]
pub struct PendingTell {
    pub date: String,
    pub server_addr: String,
    pub channel: Option<String>,
    pub source_nick: String,
    pub target_nick: String,
    pub message: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = pending_tells)]
pub struct NewPendingTell<'a> {
    pub date: &'a str,
    pub server_addr: &'a str,
    pub channel: Option<&'a str>,
    pub source_nick: &'a str,
    pub target_nick: &'a str,
    pub message: &'a str,
}

#[derive(Debug, Queryable)]
pub struct Location {
    pub server: String,
    pub nick: String,
    pub location: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = location_cache)]
pub struct NewLocation<'a> {
    pub server: &'a str,
    pub nick: &'a str,
    pub location: &'a str,
}

#[derive(Debug, Queryable)]
pub struct SeenUser {
    pub server_addr: String,
    pub channel: String,
    pub nick: String,
    pub message: String,
    pub time: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = seen_users)]
pub struct NewSeenUser<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub nick: &'a str,
    pub message: &'a str,
    pub time: &'a str,
}

#[derive(Debug, Queryable)]
pub struct Geocode {
    pub location: String,
    pub latitude: f32,
    pub longitude: f32,
    pub reverse_location: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = geocode_cache)]
pub struct NewGeocode<'a> {
    pub location: &'a str,
    pub latitude: f32,
    pub longitude: f32,
    pub reverse_location: &'a str,
}

#[derive(Debug, Queryable)]
pub struct Quote {
    pub id: i32,
    pub server_addr: String,
    pub channel: String,
    pub nick: String,
    pub quote: String,
    pub created_at: Option<String>,
    pub added_by: Option<String>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = quotes)]
pub struct NewQuote<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub nick: &'a str,
    pub quote: &'a str,
    pub created_at: &'a str,
    pub added_by: &'a str,
}

#[derive(Debug, Queryable)]
pub struct ListenBrainz {
    pub server: String,
    pub nick: String,
    pub listenbrainz_user: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = listenbrainz_cache)]
pub struct NewListenBrainz<'a> {
    pub server: &'a str,
    pub nick: &'a str,
    pub listenbrainz_user: &'a str,
}

#[derive(Debug, Queryable)]
pub struct Admin {
    pub id: i32,
    pub server_addr: String,
    pub channel: String,
    pub account: Option<String>,
    pub hostmask: Option<String>,
    pub level: String,
    pub added_at: String,
    pub added_by: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = admins)]
pub struct NewAdmin<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub account: Option<&'a str>,
    pub hostmask: Option<&'a str>,
    pub level: &'a str,
    pub added_at: &'a str,
    pub added_by: &'a str,
}

#[derive(Debug, Queryable)]
pub struct BanEntry {
    pub id: i32,
    pub server_addr: String,
    pub channel: String,
    pub kind: String,
    pub mask: String,
    pub oper: String,
    pub begin_at: String,
    pub end_at: Option<String>,
    pub removed_at: Option<String>,
    pub removed_by: Option<String>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = ban_entries)]
pub struct NewBanEntry<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub kind: &'a str,
    pub mask: &'a str,
    pub oper: &'a str,
    pub begin_at: &'a str,
    pub end_at: Option<&'a str>,
    pub removed_at: Option<&'a str>,
    pub removed_by: Option<&'a str>,
}

#[derive(Debug, Queryable)]
pub struct BanComment {
    pub id: i32,
    pub ban_id: i32,
    pub oper: String,
    pub comment: String,
    pub at: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = ban_comments)]
pub struct NewBanComment<'a> {
    pub ban_id: i32,
    pub oper: &'a str,
    pub comment: &'a str,
    pub at: &'a str,
}

#[derive(Debug, Queryable)]
pub struct BanNick {
    pub id: i32,
    pub ban_id: i32,
    pub full_mask: String,
    pub log: Option<String>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = ban_nicks)]
pub struct NewBanNick<'a> {
    pub ban_id: i32,
    pub full_mask: &'a str,
    pub log: Option<&'a str>,
}

#[derive(Debug, Queryable)]
pub struct ProtectionLog {
    pub id: i32,
    pub server_addr: String,
    pub channel: String,
    pub nick: String,
    pub hostmask: Option<String>,
    pub protection_type: String,
    pub message: Option<String>,
    pub at: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = protection_log)]
pub struct NewProtectionLog<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub nick: &'a str,
    pub hostmask: Option<&'a str>,
    pub protection_type: &'a str,
    pub message: Option<&'a str>,
    pub at: &'a str,
}

#[derive(Debug, Queryable)]
pub struct UserSession {
    pub id: i32,
    pub server_addr: String,
    pub nick: String,
    pub account: Option<String>,
    pub hostmask: Option<String>,
    pub realname: Option<String>,
    pub updated_at: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = user_sessions)]
pub struct NewUserSession<'a> {
    pub server_addr: &'a str,
    pub nick: &'a str,
    pub account: Option<&'a str>,
    pub hostmask: Option<&'a str>,
    pub realname: Option<&'a str>,
    pub updated_at: &'a str,
}

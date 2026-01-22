// Copyright (C) 2026  davic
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

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use ipnetwork::IpNetwork;
use irc::client::prelude::*;
use irc::client::Sender;
use lazy_static::lazy_static;
use lru::LruCache;
use slog::Logger;

use crate::config::{Config, ServerCfg};
use crate::errors::*;

// LRU caches for performance
lazy_static! {
    // Cache account lookups (server+nick -> Option<account>)
    static ref ACCOUNT_CACHE: RwLock<LruCache<(String, String), Option<String>>> =
        RwLock::new(LruCache::new(std::num::NonZeroUsize::new(500).unwrap()));

    // Cache hostmask match results (mask+fullmask -> bool)
    static ref HOSTMASK_MATCH_CACHE: RwLock<LruCache<(String, String), bool>> =
        RwLock::new(LruCache::new(std::num::NonZeroUsize::new(1000).unwrap()));
}

//
// Utility Functions
//

/// Format seconds into human-readable duration string
fn format_duration(seconds: i64) -> String {
    if seconds >= 31536000 {
        let years = seconds / 31536000;
        if seconds % 31536000 == 0 {
            return format!("{}y", years);
        }
    }
    if seconds >= 604800 {
        let weeks = seconds / 604800;
        if seconds % 604800 == 0 {
            return format!("{}w", weeks);
        }
    }
    if seconds >= 86400 {
        let days = seconds / 86400;
        if seconds % 86400 == 0 {
            return format!("{}d", days);
        }
    }
    if seconds >= 3600 {
        let hours = seconds / 3600;
        if seconds % 3600 == 0 {
            return format!("{}h", hours);
        }
    }
    if seconds >= 60 {
        let minutes = seconds / 60;
        if seconds % 60 == 0 {
            return format!("{}m", minutes);
        }
    }

    // Complex duration, show largest units
    let mut result = String::new();
    let mut remaining = seconds;

    if remaining >= 86400 {
        let days = remaining / 86400;
        result.push_str(&format!("{}d", days));
        remaining %= 86400;
    }
    if remaining >= 3600 {
        let hours = remaining / 3600;
        result.push_str(&format!("{}h", hours));
        remaining %= 3600;
    }
    if remaining >= 60 {
        let minutes = remaining / 60;
        result.push_str(&format!("{}m", minutes));
    }

    if result.is_empty() {
        format!("{}s", seconds)
    } else {
        result
    }
}

/// Parse duration string like "1h30m" or "1d" into seconds
/// Supports: y (year), w (week), d (day), h (hour), m (minute), s (second)
/// Special values: -1 (permanent), 0s (immediate)
pub fn parse_duration(s: &str) -> Result<i64> {
    let s = s.trim();

    // Handle special cases
    if s == "-1" {
        // Permanent ban
        return Ok(-1);
    }

    if s.is_empty() || s == "0" || s == "0s" {
        return Ok(0);
    }

    let mut total_seconds = 0i64;
    let mut current_num = String::new();

    for ch in s.chars() {
        if ch.is_ascii_digit() {
            current_num.push(ch);
        } else {
            if current_num.is_empty() {
                return Err(format!("Invalid duration format: {}", s).into());
            }

            let num: i64 = current_num
                .parse()
                .map_err(|_| format!("Invalid number in duration: {}", current_num))?;
            current_num.clear();

            let multiplier = match ch {
                'y' => 365 * 24 * 60 * 60,
                'w' => 7 * 24 * 60 * 60,
                'd' => 24 * 60 * 60,
                'h' => 60 * 60,
                'm' => 60,
                's' => 1,
                _ => return Err(format!("Invalid duration unit: {}", ch).into()),
            };

            total_seconds += num * multiplier;
        }
    }

    if !current_num.is_empty() {
        return Err(format!("Duration string ends with number (missing unit): {}", s).into());
    }

    Ok(total_seconds)
}

/// Match a hostmask pattern against a full hostmask
/// Supports wildcards: * (any chars) and ? (single char)
/// Format: nick!user@host
/// Case-insensitive for nick, case-sensitive for user@host
fn match_hostmask(pattern: &str, fullmask: &str) -> bool {
    // Check cache first
    let cache_key = (pattern.to_string(), fullmask.to_string());
    if let Ok(cache) = HOSTMASK_MATCH_CACHE.read() {
        if let Some(&result) = cache.peek(&cache_key) {
            return result;
        }
    }

    let result = match_hostmask_impl(pattern, fullmask);

    // Update cache
    if let Ok(mut cache) = HOSTMASK_MATCH_CACHE.write() {
        cache.put(cache_key, result);
    }

    result
}

fn match_hostmask_impl(pattern: &str, fullmask: &str) -> bool {
    // Split pattern and fullmask into nick!user@host parts
    let pattern_parts: Vec<&str> = pattern.split(&['!', '@'][..]).collect();
    let fullmask_parts: Vec<&str> = fullmask.split(&['!', '@'][..]).collect();

    if pattern_parts.len() != 3 || fullmask_parts.len() != 3 {
        return false;
    }

    // Match nick (case-insensitive)
    let nick_match = wildcard_match(
        &pattern_parts[0].to_lowercase(),
        &fullmask_parts[0].to_lowercase(),
    );

    // Match user (case-sensitive)
    let user_match = wildcard_match(pattern_parts[1], fullmask_parts[1]);

    // Match host (case-sensitive, check for CIDR if it fails normal match)
    let mut host_match = wildcard_match(pattern_parts[2], fullmask_parts[2]);

    // If normal match fails, try CIDR matching
    if !host_match {
        if let Ok(is_cidr_match) = match_cidr(pattern, fullmask) {
            host_match = is_cidr_match;
        }
    }

    nick_match && user_match && host_match
}

/// Simple wildcard matching (* and ?)
fn wildcard_match(pattern: &str, text: &str) -> bool {
    let mut pattern_chars = pattern.chars().peekable();
    let mut text_chars = text.chars().peekable();

    loop {
        match (pattern_chars.peek(), text_chars.peek()) {
            (None, None) => return true,
            (Some(&'*'), _) => {
                pattern_chars.next();
                if pattern_chars.peek().is_none() {
                    return true; // * at end matches rest
                }
                // Try matching * with 0..n characters
                while text_chars.peek().is_some() {
                    if wildcard_match(
                        &pattern_chars.clone().collect::<String>(),
                        &text_chars.clone().collect::<String>(),
                    ) {
                        return true;
                    }
                    text_chars.next();
                }
                return false;
            }
            (Some(&'?'), Some(_)) => {
                pattern_chars.next();
                text_chars.next();
            }
            (Some(&p), Some(&t)) if p == t => {
                pattern_chars.next();
                text_chars.next();
            }
            _ => return false,
        }
    }
}

/// Match CIDR pattern against an IP address
/// Supports: *!*@192.168.1.0/24 or *!*@2001:db8::/32
fn match_cidr(pattern: &str, fullmask: &str) -> Result<bool> {
    // Extract host part from pattern
    let pattern_host = pattern
        .split('@')
        .nth(1)
        .ok_or_else(|| "Invalid pattern format".to_string())?;

    // Extract host part from fullmask
    let fullmask_host = fullmask
        .split('@')
        .nth(1)
        .ok_or_else(|| "Invalid fullmask format".to_string())?;

    // Check if pattern contains CIDR notation
    if !pattern_host.contains('/') {
        return Ok(false); // Not a CIDR pattern
    }

    // Parse CIDR network
    let network: IpNetwork = pattern_host
        .parse()
        .map_err(|_| format!("Invalid CIDR notation: {}", pattern_host))?;

    // Parse target IP
    let ip: std::net::IpAddr = fullmask_host
        .parse()
        .map_err(|_| format!("Invalid IP address: {}", fullmask_host))?;

    // Check if IP is in network
    Ok(network.contains(ip))
}

/// Match account pattern
fn match_account(pattern: &str, account: &str) -> bool {
    // Simple case-insensitive wildcard match for accounts
    wildcard_match(&pattern.to_lowercase(), &account.to_lowercase())
}

/// Normalize a ban mask (convert "nick" to "*!*@host")
/// Note: The $channel suffix is added separately when sending MODE to IRC
fn normalize_mask(cfg: &ServerCfg, mask: &str) -> String {
    use schema::user_sessions::dsl as sessions_dsl;

    if mask.contains('!') && mask.contains('@') {
        // Full format - extract host only (strip nick!user part)
        if let Some(host) = mask.split('@').nth(1) {
            format!("*!*@{}", host)
        } else {
            mask.to_string()
        }
    } else if mask.contains('!') {
        // Has nick!user but no host
        format!("*!*@*")
    } else if mask.starts_with('$') {
        // Extended ban format - don't normalize
        mask.to_string()
    } else if mask.contains('@') {
        // Hostmask format (user@host or *!*@host) - use as-is
        mask.to_string()
    } else {
        // Just a nick - look up user's hostmask
        let users: Vec<models::UserSession> = super::with_database(cfg, |db| {
            Ok(sessions_dsl::user_sessions
                .filter(sessions_dsl::server_addr.eq(&cfg.address))
                .filter(sessions_dsl::nick.eq(mask))
                .filter(sessions_dsl::hostmask.is_not_null())
                .load::<models::UserSession>(db)?)
        })
        .unwrap_or_default();

        if let Some(user) = users.first() {
            if let Some(ref hostmask) = user.hostmask {
                // Extract host from full mask (nick!user@host)
                if let Some(host) = hostmask.split('@').nth(1) {
                    return format!("*!*@{}", host);
                }
            }
        }
        // Fallback to default if user not found
        format!("{}!*@*", mask)
    }
}

/// Extract nick from fullmask (nick!user@host)
#[allow(dead_code)]
fn extract_nick(fullmask: &str) -> &str {
    fullmask.split('!').next().unwrap_or(fullmask)
}

/// Extract user from fullmask (nick!user@host)
#[allow(dead_code)]
fn extract_user(fullmask: &str) -> &str {
    if let Some(after_bang) = fullmask.split('!').nth(1) {
        after_bang.split('@').next().unwrap_or("")
    } else {
        ""
    }
}

/// Extract host from fullmask (nick!user@host)
#[allow(dead_code)]
fn extract_host(fullmask: &str) -> &str {
    fullmask.split('@').nth(1).unwrap_or("")
}

//
// Admin System & Permission Checking (Phase 2)
//

use crate::models;
use crate::schema;
use chrono::Utc;
use diesel;
use diesel::prelude::*;

/// Add an admin to the database
fn admin_add(
    cfg: &ServerCfg,
    channel: &str,
    account: Option<&str>,
    hostmask: Option<&str>,
    level: &str,
    added_by: &str,
) -> Result<()> {
    let now = Utc::now().to_rfc3339();

    let new_admin = models::NewAdmin {
        server_addr: &cfg.address,
        channel,
        account,
        hostmask,
        level,
        added_at: &now,
        added_by,
    };

    super::with_database(cfg, |db| {
        diesel::insert_into(schema::admins::table)
            .values(&new_admin)
            .execute(db)?;
        Ok(())
    })
}

/// Remove an admin from the database
fn admin_del(cfg: &ServerCfg, channel: &str, identifier: &str) -> Result<bool> {
    use schema::admins::dsl;

    super::with_database(cfg, |db| {
        let deleted = diesel::delete(
            dsl::admins
                .filter(dsl::server_addr.eq(&cfg.address))
                .filter(dsl::channel.eq(channel))
                .filter(dsl::account.eq(identifier).or(dsl::hostmask.eq(identifier))),
        )
        .execute(db)?;

        Ok(deleted > 0)
    })
}

/// List all admins for a channel
fn admin_list(cfg: &ServerCfg, channel: &str) -> Result<Vec<models::Admin>> {
    use schema::admins::dsl;

    super::with_database(cfg, |db| {
        Ok(dsl::admins
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::channel.eq(channel))
            .order_by(dsl::level.asc())
            .load::<models::Admin>(db)?)
    })
}

/// Get info about a specific admin
fn admin_info(cfg: &ServerCfg, channel: &str, identifier: &str) -> Result<Option<models::Admin>> {
    use schema::admins::dsl;

    super::with_database(cfg, |db| {
        Ok(dsl::admins
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::channel.eq(channel))
            .filter(dsl::account.eq(identifier).or(dsl::hostmask.eq(identifier)))
            .first::<models::Admin>(db)
            .optional()?)
    })
}

/// Check if a user is an admin with the required level
/// Returns the admin level if found, None otherwise
fn get_user_admin_level(
    cfg: &ServerCfg,
    srv: &Sender,
    channel: &str,
    nick: &str,
    fullmask: &str,
) -> Result<Option<String>> {
    use schema::admins::dsl;

    // Get the user's account, sending WHOX if needed
    let account = get_user_account_with_whois(cfg, srv, nick)?;

    super::with_database(cfg, |db| {
        // Check account-based admin first (if user is authenticated)
        if let Some(ref acc) = account {
            if let Some(admin) = dsl::admins
                .filter(dsl::server_addr.eq(&cfg.address))
                .filter(dsl::channel.eq(channel))
                .filter(dsl::account.eq(acc))
                .first::<models::Admin>(db)
                .optional()?
            {
                return Ok(Some(admin.level));
            }
        }

        // Fall back to hostmask-based admin
        let admins = dsl::admins
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::channel.eq(channel))
            .filter(dsl::hostmask.is_not_null())
            .load::<models::Admin>(db)?;

        for admin in admins {
            if let Some(ref mask) = admin.hostmask {
                if match_hostmask(mask, fullmask) {
                    return Ok(Some(admin.level));
                }
            }
        }

        Ok(None)
    })
}

/// Check if a user has at least the specified admin level
fn is_admin(
    cfg: &ServerCfg,
    srv: &Sender,
    channel: &str,
    nick: &str,
    fullmask: &str,
    min_level: &str,
) -> Result<bool> {
    // Check config owners first (always have owner level)
    // Owners can be specified as nicknames or account names ($a:accountname)
    for owner in &cfg.owners {
        if owner.starts_with("$a:") {
            // Account-based owner
            let account_pattern = &owner[3..]; // Strip "$a:" prefix
            let user_account_result = get_user_account_with_whois(cfg, srv, nick);
            eprintln!(
                "[chantracker] Checking account-based owner: nick={} pattern={} user_account={:?}",
                nick, account_pattern, user_account_result
            );
            if let Ok(Some(user_account)) = user_account_result {
                if match_account(account_pattern, &user_account) {
                    eprintln!(
                        "[chantracker] Global owner match: nick={} account={} pattern={}",
                        nick, user_account, account_pattern
                    );
                    return Ok(true);
                } else {
                    eprintln!(
                        "[chantracker] Account pattern mismatch: pattern={} user_account={}",
                        account_pattern, user_account
                    );
                }
            }
        } else {
            // Nick-based owner (backward compatible)
            if owner.to_lowercase() == nick.to_lowercase() {
                eprintln!(
                    "[chantracker] Global owner match: nick={} owner={}",
                    nick, owner
                );
                return Ok(true);
            }
        }
    }

    eprintln!(
        "[chantracker] No global owner match for nick={}, checking database admins in channel={}",
        nick, channel
    );
    let user_level = get_user_admin_level(cfg, srv, channel, nick, fullmask)?;

    match user_level.as_deref() {
        Some("owner") => Ok(true), // owner can do anything
        Some("op") => Ok(min_level == "op" || min_level == "protected"),
        Some("protected") => Ok(min_level == "protected"),
        _ => {
            eprintln!("[chantracker] Permission denied: nick={} channel={} required_level={} user_level={:?}",
                     nick, channel, min_level, user_level);
            Ok(false)
        }
    }
}

//
// Account Tracking & User Session Management
//

/// Update user session in database
fn update_user_session(
    cfg: &ServerCfg,
    nick: &str,
    account: Option<&str>,
    hostmask: Option<&str>,
    realname: Option<&str>,
) -> Result<()> {
    use schema::user_sessions::dsl;

    let now = Utc::now().to_rfc3339();

    let new_session = models::NewUserSession {
        server_addr: &cfg.address,
        nick,
        account,
        hostmask,
        realname,
        updated_at: &now,
    };

    super::with_database(cfg, |db| {
        diesel::insert_into(dsl::user_sessions)
            .values(&new_session)
            .on_conflict((dsl::server_addr, dsl::nick))
            .do_update()
            .set((
                dsl::account.eq(account),
                dsl::hostmask.eq(hostmask),
                dsl::realname.eq(realname),
                dsl::updated_at.eq(&now),
            ))
            .execute(db)?;
        Ok(())
    })?;

    // Update account cache
    if let Ok(mut cache) = ACCOUNT_CACHE.write() {
        cache.put(
            (cfg.address.clone(), nick.to_string()),
            account.map(|s| s.to_string()),
        );
    }

    Ok(())
}

/// Send WHOIS query for a user
fn send_whois(srv: &irc::client::Sender, nick: &str) -> Result<()> {
    use irc::client::prelude::Command;

    eprintln!("[chantracker] Sending WHOIS query for {}", nick);
    let whois_cmd = Command::new("WHOIS", vec![nick])
        .map_err(|e| format!("Failed to create WHOIS command: {:?}", e))?;
    srv.send(whois_cmd)
        .map_err(|e| format!("Failed to send WHOIS: {:?}", e))?;

    Ok(())
}

/// Get user's account from cache or database
/// If account info is not available, returns None (WHOIS will be triggered separately)
fn get_user_account(cfg: &ServerCfg, nick: &str) -> Result<Option<String>> {
    // Check cache first
    let cache_key = (cfg.address.clone(), nick.to_string());
    if let Ok(cache) = ACCOUNT_CACHE.read() {
        if let Some(account) = cache.peek(&cache_key) {
            return Ok(account.clone());
        }
    }

    // Query database
    use schema::user_sessions::dsl;
    let account = super::with_database(cfg, |db| {
        Ok(dsl::user_sessions
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::nick.eq(nick))
            .select(dsl::account)
            .first::<Option<String>>(db)
            .optional()?
            .flatten())
    })?;

    // Update cache
    if let Ok(mut cache) = ACCOUNT_CACHE.write() {
        cache.put(cache_key, account.clone());
    }

    Ok(account)
}

/// Send WHOX query for a user and wait for response
/// WHOX allows us to get both hostmask and account in a single query
/// Falls back to standard WHO if WHOX is not supported
fn send_whox_and_wait(
    _cfg: &ServerCfg,
    srv: &irc::client::Sender,
    nick: &str,
) -> Result<()> {
    use irc::client::prelude::Command;

    // Send WHOX query: WHO <nick> %tcnuhraf,1001
    // Format specifiers:
    //   t = query type token (1001)
    //   c = channel
    //   n = nick
    //   u = user
    //   h = host
    //   r = realname
    //   a = account (0 if not logged in)
    //   f = flags
    eprintln!("[chantracker] Sending WHOX query for {}", nick);
    let whox_cmd = Command::new("WHO", vec![nick, "%tcnuhraf,1001"])
        .map_err(|e| format!("Failed to create WHOX command: {:?}", e))?;
    srv.send(whox_cmd)
        .map_err(|e| format!("Failed to send WHOX: {:?}", e))?;

    Ok(())
}

/// Check if we have user session data (indicates WHOX response received)
fn has_user_session(cfg: &ServerCfg, nick: &str) -> Result<bool> {
    use schema::user_sessions::dsl;
    super::with_database(cfg, |db| {
        Ok(dsl::user_sessions
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::nick.eq(nick))
            .select(dsl::id)
            .first::<i32>(db)
            .optional()?
            .is_some())
    })
}

/// Get user's account, sending WHOX/WHOIS if not cached
/// Automatically retries after sending queries
fn get_user_account_with_whois(
    cfg: &ServerCfg,
    srv: &irc::client::Sender,
    nick: &str,
) -> Result<Option<String>> {
    // First check if we already have account info
    if let Some(account) = get_user_account(cfg, nick)? {
        // We have account info, return it
        eprintln!("[chantracker] Found cached account for {}: {}", nick, account);
        return Ok(Some(account));
    }

    // Check if we have a session but no account
    let has_session = has_user_session(cfg, nick)?;

    if !has_session {
        // No user session data, send WHOX to populate it
        eprintln!("[chantracker] No user session for {}, sending WHOX", nick);
        send_whox_and_wait(cfg, srv, nick)?;
    } else {
        // We have a session but no account - send WHOIS to get account info
        eprintln!("[chantracker] Session exists for {} but no account, sending WHOIS", nick);
        send_whois(srv, nick)?;
    }

    // Wait for WHOX/WHO response, and then WHOIS if needed
    // Note: handle_who() automatically sends WHOIS when it receives a standard WHO response
    for attempt in 1..=10 {
        std::thread::sleep(std::time::Duration::from_millis(50 * attempt)); // 50ms, 100ms, ..., 500ms

        // Check if we have session data
        if has_user_session(cfg, nick)? {
            let account = get_user_account(cfg, nick)?;

            if account.is_some() {
                eprintln!(
                    "[chantracker] Got account for {} after {}ms (account={:?})",
                    nick,
                    50 * attempt,
                    account
                );
                return Ok(account);
            }

            // If we're past attempt 6 and still no account, user is probably not logged in
            if attempt >= 6 {
                eprintln!(
                    "[chantracker] No account for {} after {}ms (user may not be logged in to services)",
                    nick,
                    50 * attempt
                );
                return Ok(None);
            }
        }
    }

    // If still no data after retries, user doesn't exist or query failed
    eprintln!("[chantracker] No response for {} after 500ms", nick);
    Ok(None)
}

/// Get user's hostmask, sending WHOX if not cached
/// Returns the host part only (for use in *!*@host patterns)
/// Automatically retries after sending WHOX command
fn get_user_host_with_who(
    cfg: &ServerCfg,
    srv: &irc::client::Sender,
    channel: &str,
    nick: &str,
) -> Result<String> {
    use schema::user_sessions::dsl;

    // Try to get user's hostmask from database
    let hostmask = super::with_database(cfg, |db| {
        Ok(dsl::user_sessions
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::nick.eq(nick))
            .select(dsl::hostmask)
            .first::<Option<String>>(db)
            .optional()?)
    })?;

    if let Some(Some(fullmask)) = hostmask {
        // Extract host from full mask (nick!user@host)
        if let Some(host) = fullmask.split('@').nth(1) {
            return Ok(host.to_string());
        }
    }

    // If no hostmask found, send WHOX to populate it and retry
    eprintln!("[chantracker] No hostmask info for {} in {}, sending WHOX", nick, channel);
    send_whox_and_wait(cfg, srv, nick)?;

    // Wait for WHOX response with shorter delays
    for attempt in 1..=3 {
        std::thread::sleep(std::time::Duration::from_millis(50 * attempt)); // 50ms, 100ms, 150ms

        let hostmask = super::with_database(cfg, |db| {
            Ok(dsl::user_sessions
                .filter(dsl::server_addr.eq(&cfg.address))
                .filter(dsl::nick.eq(nick))
                .select(dsl::hostmask)
                .first::<Option<String>>(db)
                .optional()?)
        })?;

        if let Some(Some(fullmask)) = hostmask {
            // Extract host from full mask (nick!user@host)
            if let Some(host) = fullmask.split('@').nth(1) {
                eprintln!("[chantracker] Got hostmask for {} after {}ms", nick, 50 * attempt);
                return Ok(host.to_string());
            }
        }
    }

    // Give up after retries
    Err(format!(
        "Unable to get hostmask for {} after 300ms. User may not be in channel.",
        nick
    )
    .into())
}

/// Handle JOIN event - track user hostmask and account (via extended-join)
/// Standard JOIN: :nick!user@host JOIN #channel
/// Extended JOIN: :nick!user@host JOIN #channel accountname :realname
pub fn handle_join(cfg: &ServerCfg, _srv: &Sender, _log: &Logger, msg: &Message) -> Result<()> {
    let nick = match msg.source_nickname() {
        Some(n) => n,
        None => return Ok(()),
    };

    // Get the full hostmask from prefix
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", nick));

    // Try to extract account and realname if extended-join is enabled
    // Extended JOIN: JOIN <channel> <account> <realname>
    let (account, realname) = match &msg.command {
        Command::JOIN(channel, key_or_account, realname_opt) => {
            // If there's a second parameter, it's the account (with extended-join)
            // The third parameter is the realname
            if let Some(account_str) = key_or_account {
                let account = if account_str == "*" {
                    None // "*" means not logged in
                } else {
                    Some(account_str.as_str())
                };
                let realname = realname_opt.as_deref();
                eprintln!(
                    "[chantracker] Extended JOIN: {} to {} with account={:?} realname={:?}",
                    nick, channel, account, realname
                );
                (account, realname)
            } else {
                // Standard JOIN
                (None, None)
            }
        }
        _ => (None, None),
    };

    // Update session with all available info
    update_user_session(cfg, nick, account, Some(&fullmask), realname)?;

    // TODO Phase 6: Check for permanent bans and kick if matched

    Ok(())
}

/// Handle ACCOUNT notification - update user's account when they login/logout
/// ACCOUNT message: :nick!user@host ACCOUNT accountname (or * for logout)
pub fn handle_account(cfg: &ServerCfg, _srv: &Sender, _log: &Logger, msg: &Message) -> Result<()> {
    let nick = match msg.source_nickname() {
        Some(n) => n,
        None => return Ok(()),
    };

    // ACCOUNT message has one parameter: the account name (or "*" for logout)
    if let Command::Raw(ref cmd, ref args, ..) = msg.command {
        if cmd == "ACCOUNT" && !args.is_empty() {
            let account = if args[0] == "*" {
                None // User logged out
            } else {
                Some(args[0].as_str())
            };

            eprintln!(
                "[chantracker] ACCOUNT notify: {} -> {:?}",
                nick, account
            );

            // Update the user's account in the database
            update_user_session(cfg, nick, account, None, None)?;
        }
    }

    Ok(())
}

/// Handle NAMES list - proactively query account info for all users
/// RPL_NAMREPLY (353): ":server 353 <client> <symbol> <channel> :<nick1> <nick2> ..."
pub fn handle_names(
    _cfg: &ServerCfg,
    _srv: &Sender,
    _log: &Logger,
    args: &[String],
) -> Result<()> {
    // NAMES response format: [our_nick, "=" or "@" or "*", channel, "nick1 nick2 ..."]
    // The nicks are in the last argument
    if args.len() < 4 {
        return Ok(());
    }

    let channel = &args[2];
    let nicks_str = &args[3];

    // Parse nicks (may have prefixes like @, +, etc.)
    let nicks: Vec<&str> = nicks_str
        .split_whitespace()
        .map(|n| {
            // Strip mode prefixes (@, +, %, etc.)
            n.trim_start_matches(&['@', '+', '%', '&', '~'][..])
        })
        .collect();

    eprintln!(
        "[chantracker] Got NAMES for {} with {} users (will populate via extended-join)",
        channel,
        nicks.len()
    );

    // Don't spam WHOX for all users - it floods the send queue and causes delays
    // Instead, rely on:
    // 1. Extended-join to cache account info as users join
    // 2. ACCOUNT notifications for login/logout
    // 3. On-demand WHOX only when needed for ban/quiet operations

    Ok(())
}

/// Handle WHOX response - track user hostmask AND account
/// RPL_WHOXREPLY (354): ":server 354 <client> <querytype> <channel> <nick> <user> <host> <realname> <account> <flags>"
/// This is much faster than separate WHO + WHOIS queries
pub fn handle_whox(
    cfg: &ServerCfg,
    _srv: &Sender,
    _log: &Logger,
    args: &[String],
) -> Result<()> {
    // WHOX response format with %tcnuhraf,1001:
    // args[0] = our_nick
    // args[1] = query type token (1001)
    // args[2] = channel
    // args[3] = nick
    // args[4] = user
    // args[5] = host
    // args[6] = realname
    // args[7] = account (0 if not logged in)
    // args[8] = flags
    if args.len() < 9 {
        eprintln!(
            "[chantracker] WHOX response has insufficient args: {:?}",
            args
        );
        return Ok(());
    }

    let query_type = &args[1];
    // Only process our WHOX queries (token 1001)
    if query_type != "1001" {
        return Ok(());
    }

    let nick = &args[3];
    let user = &args[4];
    let host = &args[5];
    let realname = &args[6];
    let account = &args[7];

    let fullmask = format!("{}!{}@{}", nick, user, host);

    // Account is "0" if user is not logged in
    let account_name = if account == "0" {
        None
    } else {
        Some(account.as_str())
    };

    eprintln!(
        "[chantracker] WHOX info: nick={} fullmask={} account={:?}",
        nick, fullmask, account_name
    );

    // Update session with both hostmask and account in one go!
    update_user_session(cfg, nick, account_name, Some(&fullmask), Some(realname))?;

    Ok(())
}

/// Handle WHO response - track user hostmask (fallback for servers without WHOX)
/// RPL_WHOREPLY (352): ":server 352 <client> <channel> <user> <host> <server> <nick> <flags> :<hopcount> <realname>"
///
/// IMPORTANT: Standard WHO does NOT include account information. When we receive this
/// instead of WHOX (354), it means the server doesn't support WHOX and we need to
/// send a WHOIS query to get account information.
pub fn handle_who(
    cfg: &ServerCfg,
    srv: &Sender,
    _log: &Logger,
    args: &[String],
    suffix: Option<&str>,
) -> Result<()> {
    // WHO response format args: [our_nick, channel, user, host, server, nick, flags]
    // suffix contains: "<hopcount> <realname>"
    if args.len() < 7 {
        eprintln!(
            "[chantracker] WHO response has insufficient args: {:?}",
            args
        );
        return Ok(());
    }

    let user = &args[2];
    let host = &args[3];
    let nick = &args[5];

    let fullmask = format!("{}!{}@{}", nick, user, host);

    eprintln!(
        "[chantracker] WHO info (standard): nick={} fullmask={} (WHOX not supported, will query WHOIS for account)",
        nick, fullmask
    );

    // Update session with hostmask (but leave account as None for now)
    update_user_session(cfg, nick, None, Some(&fullmask), None)?;

    // Also try to extract realname from suffix if provided
    if let Some(suffix_str) = suffix {
        // Format is "<hopcount> <realname>", split on first space
        if let Some(realname_pos) = suffix_str.find(' ') {
            let realname = &suffix_str[realname_pos + 1..];
            if !realname.is_empty() {
                update_user_session(cfg, nick, None, None, Some(realname))?;
            }
        }
    }

    // Since we got standard WHO instead of WHOX, immediately send WHOIS to get account
    eprintln!("[chantracker] Standard WHO received, sending WHOIS for account info: {}", nick);
    send_whois(srv, nick)?;

    Ok(())
}

/// Handle WHOIS response - track user account
/// RPL_WHOISACCOUNT (330): ":server 330 our_nick target_nick account :is logged in as"
pub fn handle_whois_account(
    cfg: &ServerCfg,
    _srv: &Sender,
    _log: &Logger,
    args: &[String],
) -> Result<()> {
    // WHOIS response format args: [our_nick, target_nick, account]
    // The suffix ":is logged in as" is separate
    if args.len() < 3 {
        eprintln!(
            "[chantracker] WHOIS response has insufficient args: {:?}",
            args
        );
        return Ok(());
    }

    // args[0] is our nick, args[1] is the target nick, args[2] is the account name
    let nick = &args[1];
    let account = &args[2];

    eprintln!(
        "[chantracker] WHOIS account info: nick={} account={}",
        nick, account
    );

    // Update session with account info
    update_user_session(cfg, nick, Some(account), None, None)?;

    Ok(())
}

//
// Log Channel Notifications
//

/// Send a notification to the log channel if configured
fn send_log_notification(cfg: &ServerCfg, srv: &Sender, channel: &str, message: &str) {
    // Find the channel config to get log_channel
    if let Some(channel_cfg) = cfg.channels.iter().find(|c| c.name == channel) {
        if let Some(ref log_channel) = channel_cfg.log_channel {
            // Send notification to log channel
            let _ = srv.send_privmsg(log_channel, message);
        }
    }
}

//
// Admin Commands
//

/// Handle .admin command
pub fn handle_admin_command(
    cfg: &ServerCfg,
    srv: &Sender,
    _log: &Logger,
    msg: &Message,
    args: &str,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    let target = msg.response_target().unwrap_or(source_nick);
    let private = target == source_nick;

    let parts: Vec<&str> = args.split_whitespace().collect();
    if parts.is_empty() {
        return Ok("Usage: .admin <add|del|list|info> [#channel] <args>".to_string());
    }

    let subcmd = parts[0];
    let remaining = &parts[1..];

    match subcmd {
        "add" => {
            // .admin add [#channel] <account|hostmask> <level>
            if remaining.len() < 2 {
                return Ok(
                    "Usage: .admin add [#channel] <account|hostmask> <owner|op|protected>"
                        .to_string(),
                );
            }

            let (channel, identifier, level) = if remaining[0].starts_with('#') {
                if remaining.len() < 3 {
                    return Ok(
                        "Usage: .admin add #channel <account|hostmask> <owner|op|protected>"
                            .to_string(),
                    );
                }
                (remaining[0], remaining[1], remaining[2])
            } else {
                if private {
                    return Ok("Usage: .admin add #channel <account|hostmask> <owner|op|protected> (channel required in private message)".to_string());
                }
                (target, remaining[0], remaining[1])
            };

            // Check permission (only owners can add admins)
            if !is_admin(cfg, srv, channel, source_nick, &fullmask, "owner")? {
                return Ok("Permission denied: owner level required".to_string());
            }

            // Validate level
            if level != "owner" && level != "op" && level != "protected" {
                return Ok("Invalid level. Must be: owner, op, or protected".to_string());
            }

            // Determine if it's an account or hostmask
            let (account, hostmask) = if identifier.contains('!') || identifier.contains('@') {
                (None, Some(identifier))
            } else {
                (Some(identifier), None)
            };

            admin_add(cfg, channel, account, hostmask, level, source_nick)?;

            Ok(format!("Added {} as {} in {}", identifier, level, channel))
        }

        "del" => {
            // .admin del [#channel] <account|hostmask>
            if remaining.is_empty() {
                return Ok("Usage: .admin del [#channel] <account|hostmask>".to_string());
            }

            let (channel, identifier) = if remaining[0].starts_with('#') {
                if remaining.len() < 2 {
                    return Ok("Usage: .admin del #channel <account|hostmask>".to_string());
                }
                (remaining[0], remaining[1])
            } else {
                if private {
                    return Ok("Usage: .admin del #channel <account|hostmask> (channel required in private message)".to_string());
                }
                (target, remaining[0])
            };

            // Check permission
            if !is_admin(cfg, srv, channel, source_nick, &fullmask, "owner")? {
                return Ok("Permission denied: owner level required".to_string());
            }

            if admin_del(cfg, channel, identifier)? {
                Ok(format!("Removed {} from admins in {}", identifier, channel))
            } else {
                Ok(format!("Admin {} not found in {}", identifier, channel))
            }
        }

        "list" => {
            // .admin list [#channel]
            let channel = if !remaining.is_empty() && remaining[0].starts_with('#') {
                remaining[0]
            } else {
                if private {
                    return Ok("Usage: .admin list #channel (channel required in private message)".to_string());
                }
                target
            };

            // Check permission (op or owner can list)
            if !is_admin(cfg, srv, channel, source_nick, &fullmask, "op")? {
                return Ok("Permission denied: op level required".to_string());
            }

            let admins = admin_list(cfg, channel)?;
            if admins.is_empty() {
                return Ok(format!("No admins configured for {}", channel));
            }

            let mut response = format!("Admins for {}:\n", channel);
            for admin in admins {
                let identifier = admin
                    .account
                    .as_ref()
                    .or(admin.hostmask.as_ref())
                    .map(|s| s.as_str())
                    .unwrap_or("unknown");
                response.push_str(&format!("  {} ({})\n", identifier, admin.level));
            }

            Ok(response.trim_end().to_string())
        }

        "info" => {
            // .admin info [#channel] <account|hostmask>
            if remaining.is_empty() {
                return Ok("Usage: .admin info [#channel] <account|hostmask>".to_string());
            }

            let (channel, identifier) = if remaining[0].starts_with('#') {
                if remaining.len() < 2 {
                    return Ok("Usage: .admin info #channel <account|hostmask>".to_string());
                }
                (remaining[0], remaining[1])
            } else {
                if private {
                    return Ok("Usage: .admin info #channel <account|hostmask> (channel required in private message)".to_string());
                }
                (target, remaining[0])
            };

            // Check permission
            if !is_admin(cfg, srv, channel, source_nick, &fullmask, "op")? {
                return Ok("Permission denied: op level required".to_string());
            }

            match admin_info(cfg, channel, identifier)? {
                Some(admin) => {
                    let id = admin
                        .account
                        .as_ref()
                        .or(admin.hostmask.as_ref())
                        .map(|s| s.as_str())
                        .unwrap_or("unknown");
                    Ok(format!(
                        "Admin {}: level={}, added by {} on {}",
                        id, admin.level, admin.added_by, admin.added_at
                    ))
                }
                None => Ok(format!("Admin {} not found in {}", identifier, channel)),
            }
        }

        _ => Ok(format!(
            "Unknown subcommand: {}. Use: add, del, list, or info",
            subcmd
        )),
    }
}

//
// Ban Tracking & Management (Phase 3)
//

/// Add a ban to the database and send MODE to IRC
fn add_ban(
    cfg: &ServerCfg,
    srv: &Sender,
    channel: &str,
    kind: &str,
    mask: &str,
    oper: &str,
    duration_secs: i64,
    reason: Option<&str>,
) -> Result<i32> {
    use schema::ban_entries::dsl;

    let now = Utc::now();
    let begin_at = now.to_rfc3339();
    let end_at = if duration_secs == -1 {
        None
    } else {
        Some((now + chrono::Duration::seconds(duration_secs)).to_rfc3339())
    };

    let normalized_mask = normalize_mask(cfg, mask);

    // Insert ban entry
    let ban_id = super::with_database(cfg, |db| {
        let new_ban = models::NewBanEntry {
            server_addr: &cfg.address,
            channel,
            kind,
            mask: &normalized_mask,
            oper,
            begin_at: &begin_at,
            end_at: end_at.as_deref(),
            removed_at: None,
            removed_by: None,
        };

        diesel::insert_into(dsl::ban_entries)
            .values(&new_ban)
            .execute(db)?;

        // Get the ID of the inserted ban
        Ok(dsl::ban_entries
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::channel.eq(channel))
            .filter(dsl::mask.eq(&normalized_mask))
            .filter(dsl::oper.eq(oper))
            .order_by(dsl::id.desc())
            .select(dsl::id)
            .first::<i32>(db)?)
    })?;

    // Add reason as a comment if provided
    if let Some(r) = reason {
        add_ban_comment(cfg, ban_id, oper, r)?;
    }

    // Track affected users (users currently in channel matching this mask)
    track_affected_users(cfg, ban_id, channel, &normalized_mask)?;

    // Send MODE command to IRC server
    let mode_str = match kind {
        "b" => "+b",
        "q" => "+q",
        "e" => "+e",
        "I" => "+I",
        _ => "+b",
    };

    // For bans, add channel-specific extension for proper removal later
    let mode_mask = if kind == "b" {
        format!("{}${}", normalized_mask, channel)
    } else {
        normalized_mask.clone()
    };

    let cmd = Command::new("MODE", vec![channel, mode_str, &mode_mask])
        .map_err(|e| format!("Failed to create MODE command: {:?}", e))?;
    srv.send(cmd)?;

    // Send log notification
    let kind_name = match kind {
        "b" => "Ban",
        "q" => "Quiet",
        "e" => "Exempt",
        "I" => "Invite",
        _ => "Ban",
    };
    let duration_str = if duration_secs >= 3153600000 {
        "permanent".to_string()
    } else {
        format_duration(duration_secs)
    };
    let reason_str = reason.unwrap_or("No reason");
    let log_msg = format!(
        "[{}] {} set by {} on {} (duration: {}, ID: {}) - {}",
        channel, kind_name, oper, normalized_mask, duration_str, ban_id, reason_str
    );
    send_log_notification(cfg, srv, channel, &log_msg);

    Ok(ban_id)
}

/// Remove a ban from the database and send MODE to IRC
fn remove_ban(
    cfg: &ServerCfg,
    srv: &Sender,
    channel: &str,
    kind: &str,
    mask: &str,
    oper: &str,
) -> Result<bool> {
    use schema::ban_entries::dsl;

    let normalized_mask = normalize_mask(cfg, mask);
    let now = Utc::now().to_rfc3339();

    // For bans, we need to match the stored mask (without channel suffix) but send MODE with suffix
    let mode_mask = if kind == "b" {
        format!("{}${}", normalized_mask, channel)
    } else {
        normalized_mask.clone()
    };

    let updated = super::with_database(cfg, |db| {
        Ok(diesel::update(
            dsl::ban_entries
                .filter(dsl::server_addr.eq(&cfg.address))
                .filter(dsl::channel.eq(channel))
                .filter(dsl::kind.eq(kind))
                .filter(dsl::mask.eq(&normalized_mask))
                .filter(dsl::removed_at.is_null()),
        )
        .set((dsl::removed_at.eq(&now), dsl::removed_by.eq(oper)))
        .execute(db)?)
    })?;

    if updated > 0 {
        // Send MODE command to IRC server
        let mode_str = match kind {
            "b" => "-b",
            "q" => "-q",
            "e" => "-e",
            "I" => "-I",
            _ => "-b",
        };

        let cmd = Command::new("MODE", vec![channel, mode_str, &mode_mask])
            .map_err(|e| format!("Failed to create MODE command: {:?}", e))?;
        srv.send(cmd)?;

        // Send log notification
        let kind_name = match kind {
            "b" => "Ban",
            "q" => "Quiet",
            "e" => "Exempt",
            "I" => "Invite",
            _ => "Ban",
        };
        let log_msg = format!(
            "[{}] {} removed by {} on {}",
            channel, kind_name, oper, normalized_mask
        );
        send_log_notification(cfg, srv, channel, &log_msg);

        Ok(true)
    } else {
        Ok(false)
    }
}

/// Update ban duration
fn update_ban_duration(cfg: &ServerCfg, ban_ids: &[i32], duration_secs: i64) -> Result<usize> {
    use schema::ban_entries::dsl;

    let new_end_at = if duration_secs == -1 {
        None
    } else {
        Some((Utc::now() + chrono::Duration::seconds(duration_secs)).to_rfc3339())
    };

    super::with_database(cfg, |db| {
        Ok(
            diesel::update(dsl::ban_entries.filter(dsl::id.eq_any(ban_ids)))
                .set(dsl::end_at.eq(new_end_at.as_deref()))
                .execute(db)?,
        )
    })
}

/// Add a comment to a ban
fn add_ban_comment(cfg: &ServerCfg, ban_id: i32, oper: &str, comment: &str) -> Result<()> {
    use schema::ban_comments::dsl;

    let now = Utc::now().to_rfc3339();

    super::with_database(cfg, |db| {
        let new_comment = models::NewBanComment {
            ban_id,
            oper,
            comment,
            at: &now,
        };

        diesel::insert_into(dsl::ban_comments)
            .values(&new_comment)
            .execute(db)?;
        Ok(())
    })
}

/// Track users affected by a ban
fn track_affected_users(cfg: &ServerCfg, ban_id: i32, channel: &str, mask: &str) -> Result<()> {
    use schema::ban_nicks::dsl;
    use schema::user_sessions::dsl as sessions_dsl;

    // Get users in this channel (we don't have perfect channel membership tracking,
    // so we'll just check recently active users)
    let users = super::with_database(cfg, |db| {
        Ok(sessions_dsl::user_sessions
            .filter(sessions_dsl::server_addr.eq(&cfg.address))
            .filter(sessions_dsl::hostmask.is_not_null())
            .load::<models::UserSession>(db)?)
    })?;

    super::with_database(cfg, |db| {
        for user in &users {
            if let Some(ref hostmask) = user.hostmask {
                if match_hostmask(mask, hostmask) {
                    let new_nick = models::NewBanNick {
                        ban_id,
                        full_mask: hostmask,
                        log: Some(&format!("Affected user: {} in {}", user.nick, channel)),
                    };

                    diesel::insert_into(dsl::ban_nicks)
                        .values(&new_nick)
                        .execute(db)?;
                }
            }
        }
        Ok(())
    })
}

/// Kick users matching a ban mask
fn kick_matching_users(
    cfg: &ServerCfg,
    srv: &Sender,
    log: &Logger,
    channel: &str,
    mask: &str,
    reason: &str,
) {
    use schema::user_sessions::dsl as sessions_dsl;

    debug!(
        log,
        "kick_matching_users called with channel={}, mask={}, reason={}", channel, mask, reason
    );

    let users = match super::with_database(cfg, |db| {
        Ok(sessions_dsl::user_sessions
            .filter(sessions_dsl::server_addr.eq(&cfg.address))
            .filter(sessions_dsl::hostmask.is_not_null())
            .load::<models::UserSession>(db)?)
    }) {
        Ok(users) => users,
        Err(e) => {
            warn!(log, "Failed to load users for kick: {:?}", e);
            return;
        }
    };

    debug!(log, "Loaded {} users from database", users.len());
    for user in &users {
        debug!(log, "  User: {} hostmask: {:?}", user.nick, user.hostmask);
    }

    let kick_msg = format!("Banned: {}", reason);
    let mut matched = Vec::new();

    for user in &users {
        if let Some(ref hostmask) = user.hostmask {
            debug!(log, "Checking if {} matches {}", hostmask, mask);
            if match_hostmask(mask, hostmask) {
                debug!(log, "  MATCH! Adding {} to matched list", user.nick);
                matched.push(user.nick.clone());
            }
        }
    }

    debug!(log, "Found {} matching users", matched.len());

    if !matched.is_empty() {
        let log_msg = format!(
            "[{}] Ban {} matched users: {}",
            channel,
            mask,
            matched.join(", ")
        );
        send_log_notification(cfg, srv, channel, &log_msg);
    }

    for nick in matched {
        debug!(
            log,
            "Kicking {} from {} with message: {}", nick, channel, kick_msg
        );
        if let Err(e) = Command::new("KICK", vec![channel, &nick, &kick_msg])
            .map_err(|e| format!("Failed to create KICK command: {:?}", e))
            .and_then(|cmd| {
                srv.send(cmd)
                    .map_err(|e| format!("Failed to send KICK: {:?}", e))
            })
        {
            warn!(log, "Failed to kick {}: {}", nick, e);
        }
    }
}

/// Get ban info by ID
fn get_ban_info(cfg: &ServerCfg, ban_id: i32) -> Result<Option<models::BanEntry>> {
    use schema::ban_entries::dsl;

    super::with_database(cfg, |db| {
        Ok(dsl::ban_entries
            .filter(dsl::id.eq(ban_id))
            .first::<models::BanEntry>(db)
            .optional()?)
    })
}

/// Get ban comments for a ban
fn get_ban_comments(cfg: &ServerCfg, ban_id: i32) -> Result<Vec<models::BanComment>> {
    use schema::ban_comments::dsl;

    super::with_database(cfg, |db| {
        Ok(dsl::ban_comments
            .filter(dsl::ban_id.eq(ban_id))
            .order_by(dsl::at.asc())
            .load::<models::BanComment>(db)?)
    })
}

/// Get affected users for a ban
fn get_affected_users(cfg: &ServerCfg, ban_id: i32) -> Result<Vec<models::BanNick>> {
    use schema::ban_nicks::dsl;

    super::with_database(cfg, |db| {
        Ok(dsl::ban_nicks
            .filter(dsl::ban_id.eq(ban_id))
            .load::<models::BanNick>(db)?)
    })
}

/// Search for bans matching a pattern
fn search_bans(
    cfg: &ServerCfg,
    pattern: &str,
    channel: Option<&str>,
    only_active: bool,
) -> Result<Vec<models::BanEntry>> {
    use schema::ban_entries::dsl;

    super::with_database(cfg, |db| {
        let mut query = dsl::ban_entries
            .filter(dsl::server_addr.eq(&cfg.address))
            .into_boxed();

        if let Some(ch) = channel {
            query = query.filter(dsl::channel.eq(ch));
        }

        if only_active {
            query = query.filter(dsl::removed_at.is_null());
        }

        // Simple pattern matching on mask
        if !pattern.is_empty() {
            query = query.filter(dsl::mask.like(format!("%{}%", pattern)));
        }

        Ok(query
            .order_by(dsl::id.desc())
            .limit(50)
            .load::<models::BanEntry>(db)?)
    })
}

/// Get pending (active) bans
fn get_pending_bans(
    cfg: &ServerCfg,
    channel: Option<&str>,
    kind: Option<&str>,
    oper: Option<&str>,
) -> Result<Vec<models::BanEntry>> {
    use schema::ban_entries::dsl;

    super::with_database(cfg, |db| {
        let mut query = dsl::ban_entries
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::removed_at.is_null())
            .into_boxed();

        if let Some(ch) = channel {
            query = query.filter(dsl::channel.eq(ch));
        }

        if let Some(k) = kind {
            query = query.filter(dsl::kind.eq(k));
        }

        if let Some(o) = oper {
            query = query.filter(dsl::oper.eq(o));
        }

        Ok(query
            .order_by(dsl::id.desc())
            .limit(100)
            .load::<models::BanEntry>(db)?)
    })
}

/// Check what bans match a user
fn check_bans_for_user(
    cfg: &ServerCfg,
    channel: &str,
    hostmask: &str,
) -> Result<Vec<models::BanEntry>> {
    use schema::ban_entries::dsl;

    let all_bans = super::with_database(cfg, |db| {
        Ok(dsl::ban_entries
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::channel.eq(channel))
            .filter(dsl::removed_at.is_null())
            .load::<models::BanEntry>(db)?)
    })?;

    let mut matching_bans = Vec::new();
    for ban in all_bans {
        if match_hostmask(&ban.mask, hostmask) {
            matching_bans.push(ban);
        }
    }

    Ok(matching_bans)
}

//
// Ban Commands
//

/// Handle ban/quiet/exempt commands (.b, .q, .e, .i and their un- variants)
pub fn handle_ban_command(
    cfg: &ServerCfg,
    srv: &Sender,
    _log: &Logger,
    msg: &Message,
    args: &str,
    kind: &str,
    is_unban: bool,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    let target = msg.response_target().unwrap_or(source_nick);
    let private = target == source_nick;

    // Parse: [#channel] <pattern>[,<pattern>] [duration] <reason>
    let parts: Vec<&str> = args.split_whitespace().collect();
    if parts.is_empty() {
        let usage_suffix = if is_unban {
            ""
        } else if kind == "I" || kind == "e" || kind == "q" {
            // Exempts and quiets don't need duration or reason - they're permanent masks
            ""
        } else {
            "[duration] <reason>"
        };

        return Ok(format!(
            "Usage: {} [#channel] <pattern>[,<pattern>] {}",
            if is_unban {
                format!(".u{}", kind)
            } else {
                format!(".{}", kind)
            },
            usage_suffix
        ));
    }

    let (channel, remaining) = if parts[0].starts_with('#') {
        (parts[0], &parts[1..])
    } else {
        if private {
            let cmd_name = if is_unban {
                format!(".u{}", kind)
            } else {
                format!(".{}", kind)
            };
            return Ok(format!("Usage: {} #channel <pattern> ... (channel required in private message)", cmd_name));
        }
        (target, &parts[..])
    };

    if remaining.is_empty() {
        return Ok("Must specify at least one pattern".to_string());
    }

    // Check permission
    if !is_admin(cfg, srv, channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    // Parse patterns (comma-separated)
    let patterns: Vec<&str> = remaining[0].split(',').collect();

    if is_unban {
        // Remove bans/exempts
        debug!(
            _log,
            "Removing {} with pattern {} from channel {}",
            kind,
            patterns.join(","),
            channel
        );
        let mut errors = Vec::new();
        for pattern in patterns {
            let pattern_trimmed = pattern.trim();

            // For unbans and unquiets, ensure we use hostmask format (*!*@host)
            let mask = if (kind == "b" || kind == "q") && !pattern_trimmed.contains('!') && !pattern_trimmed.contains('@') {
                // Pattern is just a nick - get the host
                match get_user_host_with_who(cfg, srv, channel, pattern_trimmed) {
                    Ok(host) => format!("*!*@{}", host),
                    Err(e) => {
                        errors.push(format!("{:?}", e));
                        continue;
                    }
                }
            } else {
                pattern_trimmed.to_string()
            };

            debug!(_log, "Calling remove_ban for pattern: {}", mask);
            match remove_ban(cfg, srv, channel, kind, &mask, source_nick) {
                Ok(true) => debug!(_log, "Successfully removed {}", mask),
                Ok(false) => debug!(_log, "Pattern {} not found", mask),
                Err(e) => errors.push(format!("Error removing {}: {:?}", mask, e)),
            }
        }
        Ok(errors.join("; "))
    } else {
        // Special handling for exempts - they don't need duration or reason
        if kind == "I" || kind == "e" {
            let mut errors = Vec::new();
            for pattern in patterns {
                if let Err(e) = add_ban(
                    cfg,
                    srv,
                    channel,
                    kind,
                    pattern.trim(),
                    &fullmask,
                    100 * 365 * 24 * 60 * 60, // Permanent
                    None,
                ) {
                    errors.push(format!("Error adding {}: {:?}", pattern.trim(), e));
                }
            }
            return Ok(errors.join("; "));
        }

        // Add bans - parse duration and reason
        if remaining.len() < 2 && kind != "q" {
            return Ok("Must specify reason (and optionally duration)".to_string());
        }

        // Try to parse duration from second argument
        let (duration_secs, reason_start_idx) =
            if remaining.len() > 1 && parse_duration(remaining[1]).is_ok() {
                (parse_duration(remaining[1])?, 2)
            } else {
                (3600, 1) // Default to 1 hour if no duration specified
            };

        let reason = if kind == "q" {
            // For quiets, remaining[1] might be duration or reason
            // If it parses as duration, no reason given; otherwise it's the reason
            if remaining.len() > 1 && parse_duration(remaining[1]).is_err() {
                Some(remaining[1..].join(" "))
            } else {
                None
            }
        } else if reason_start_idx < remaining.len() {
            Some(remaining[reason_start_idx..].join(" "))
        } else {
            None
        };

        let mut errors = Vec::new();
        for pattern in patterns {
            let pattern_trimmed = pattern.trim();

            // For bans and quiets, ensure we use hostmask format (*!*@host)
            let mask = if (kind == "b" || kind == "q") && !pattern_trimmed.contains('!') && !pattern_trimmed.contains('@') {
                // Pattern is just a nick - get the host
                match get_user_host_with_who(cfg, srv, channel, pattern_trimmed) {
                    Ok(host) => format!("*!*@{}", host),
                    Err(e) => {
                        errors.push(format!("{:?}", e));
                        continue;
                    }
                }
            } else {
                pattern_trimmed.to_string()
            };

            let normalized_pattern = normalize_mask(cfg, &mask);
            match add_ban(
                cfg,
                srv,
                channel,
                kind,
                &mask,
                &fullmask,
                duration_secs,
                reason.as_deref(),
            ) {
                Ok(_ban_id) => {
                    debug!(_log, "Ban added successfully, kind={}", kind);
                    if kind == "b" {
                        let reason_str = reason.as_deref().unwrap_or("No reason");
                        debug!(
                            _log,
                            "Calling kick_matching_users for ban on channel {} with mask {}",
                            channel,
                            normalized_pattern
                        );
                        kick_matching_users(
                            cfg,
                            srv,
                            _log,
                            channel,
                            &normalized_pattern,
                            reason_str,
                        );
                    }
                }
                Err(e) => errors.push(format!("Error adding {}: {:?}", mask, e)),
            }
        }
        Ok(errors.join("; "))
    }
}

/// Handle kick command (?k)
pub fn handle_kick_command(
    cfg: &ServerCfg,
    srv: &Sender,
    _log: &Logger,
    msg: &Message,
    args: &str,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    let target = msg.response_target().unwrap_or(source_nick);
    let private = target == source_nick;

    let parts: Vec<&str> = args.split_whitespace().collect();

    if parts.is_empty() {
        if private {
            return Ok("Usage: ?k #channel <nick> <reason> (channel required in private message)".to_string());
        } else {
            return Ok("Usage: ?k <nick> <reason>".to_string());
        }
    }

    let (channel, nick, reason) = if parts[0].starts_with('#') {
        if parts.len() < 3 {
            return Ok("Usage: ?k #channel <nick> <reason>".to_string());
        }
        (parts[0], parts[1], parts[2..].join(" "))
    } else {
        if private {
            return Ok("Usage: ?k #channel <nick> <reason> (channel required in private message)".to_string());
        }
        if parts.len() < 2 {
            return Ok("Usage: ?k <nick> <reason>".to_string());
        }
        (target, parts[0], parts[1..].join(" "))
    };

    if !is_admin(cfg, srv, channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    let cmd = Command::new("KICK", vec![channel, nick, &reason])
        .map_err(|e| format!("Failed to create KICK command: {:?}", e))?;
    srv.send(cmd)?;

    let log_msg = format!(
        "[{}] {} kicked by {} - {}",
        channel, nick, source_nick, reason
    );
    send_log_notification(cfg, srv, channel, &log_msg);

    Ok(String::new())
}

/// Handle op command (?op)
pub fn handle_op_command(
    cfg: &ServerCfg,
    srv: &Sender,
    _log: &Logger,
    msg: &Message,
    args: &str,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    let target = msg.response_target().unwrap_or(source_nick);
    let private = target == source_nick;

    let parts: Vec<&str> = args.split_whitespace().collect();

    let (channel, nick) = if parts.is_empty() {
        if private {
            return Ok("Usage: ?op #channel [nick] (channel required in private message)".to_string());
        }
        (target, source_nick)
    } else if parts[0].starts_with('#') {
        // Channel specified: ?op #channel [nick]
        let nick = if parts.len() < 2 {
            source_nick  // No nick specified, op yourself
        } else {
            parts[1]
        };
        (parts[0], nick)
    } else {
        if private {
            return Ok("Usage: ?op #channel [nick] (channel required in private message)".to_string());
        }
        (target, parts[0])
    };

    if !is_admin(cfg, srv, channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    let cmd = Command::new("MODE", vec![channel, "+o", nick])
        .map_err(|e| format!("Failed to create MODE command: {:?}", e))?;
    srv.send(cmd)?;

    let log_msg = format!("[{}] {} gave op to {}", channel, source_nick, nick);
    send_log_notification(cfg, srv, channel, &log_msg);

    Ok(String::new())
}

/// Handle deop command (?deop)
pub fn handle_deop_command(
    cfg: &ServerCfg,
    srv: &Sender,
    _log: &Logger,
    msg: &Message,
    args: &str,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    let target = msg.response_target().unwrap_or(source_nick);
    let private = target == source_nick;

    let parts: Vec<&str> = args.split_whitespace().collect();

    let (channel, nick) = if parts.is_empty() {
        if private {
            return Ok("Usage: ?deop #channel [nick] (channel required in private message)".to_string());
        }
        (target, source_nick)
    } else if parts[0].starts_with('#') {
        // Channel specified: ?deop #channel [nick]
        let nick = if parts.len() < 2 {
            source_nick  // No nick specified, deop yourself
        } else {
            parts[1]
        };
        (parts[0], nick)
    } else {
        if private {
            return Ok("Usage: ?deop #channel [nick] (channel required in private message)".to_string());
        }
        (target, parts[0])
    };

    if !is_admin(cfg, srv, channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    let cmd = Command::new("MODE", vec![channel, "-o", nick])
        .map_err(|e| format!("Failed to create MODE command: {:?}", e))?;
    srv.send(cmd)?;

    let log_msg = format!("[{}] {} took op from {}", channel, source_nick, nick);
    send_log_notification(cfg, srv, channel, &log_msg);

    Ok(String::new())
}

/// Handle mode command (?mode)
pub fn handle_mode_command(
    cfg: &ServerCfg,
    srv: &Sender,
    _log: &Logger,
    msg: &Message,
    args: &str,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    let target = msg.response_target().unwrap_or(source_nick);
    let private = target == source_nick;

    let parts: Vec<&str> = args.split_whitespace().collect();
    if parts.is_empty() {
        if private {
            return Ok("Usage: ?mode #channel <modes> [args] (channel required in private message)".to_string());
        } else {
            return Ok("Usage: ?mode <modes> [args]".to_string());
        }
    }

    let (channel, modes, mode_args) = if parts[0].starts_with('#') {
        if parts.len() < 2 {
            return Ok("Usage: ?mode #channel <modes> [args]".to_string());
        }
        (parts[0], parts[1], &parts[2..])
    } else {
        if private {
            return Ok("Usage: ?mode #channel <modes> [args] (channel required in private message)".to_string());
        }
        (target, parts[0], &parts[1..])
    };

    if !is_admin(cfg, srv, channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    let mut cmd_args = vec![channel, modes];
    for arg in mode_args {
        cmd_args.push(arg);
    }

    let cmd = Command::new("MODE", cmd_args)
        .map_err(|e| format!("Failed to create MODE command: {:?}", e))?;
    srv.send(cmd)?;

    let log_msg = format!(
        "[{}] {} set mode {} {}",
        channel,
        source_nick,
        modes,
        mode_args.join(" ")
    );
    send_log_notification(cfg, srv, channel, &log_msg);

    Ok(String::new())
}

/// Handle .info command
pub fn handle_info_command(
    cfg: &ServerCfg,
    srv: &Sender,
    msg: &Message,
    ban_id: i32,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    // Get the ban to check its channel
    let ban = match get_ban_info(cfg, ban_id)? {
        Some(b) => b,
        None => return Ok(format!("Ban #{} not found", ban_id)),
    };

    // Check permission
    if !is_admin(cfg, srv, &ban.channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    match get_ban_info(cfg, ban_id)? {
        Some(ban) => {
            let duration_str = if let Some(ref end_at) = ban.end_at {
                if let Ok(end) = chrono::DateTime::parse_from_rfc3339(end_at) {
                    let duration = end.signed_duration_since(Utc::now());
                    if duration.num_days() > 36500 {
                        "permanent".to_string()
                    } else if duration.num_seconds() > 0 {
                        format!("expires in {}s", duration.num_seconds())
                    } else {
                        "expired".to_string()
                    }
                } else {
                    "unknown".to_string()
                }
            } else {
                "permanent".to_string()
            };

            let status = if ban.removed_at.is_some() {
                format!(
                    "REMOVED by {}",
                    ban.removed_by.as_deref().unwrap_or("unknown")
                )
            } else {
                format!("ACTIVE - {}", duration_str)
            };

            Ok(format!(
                "Ban #{}: {} {} in {} - set by {} on {} - {}",
                ban.id, ban.kind, ban.mask, ban.channel, ban.oper, ban.begin_at, status
            ))
        }
        None => Ok(format!("Ban #{} not found", ban_id)),
    }
}

/// Handle .detail command
pub fn handle_detail_command(
    cfg: &ServerCfg,
    srv: &Sender,
    msg: &Message,
    ban_id: i32,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    // Get the ban to check its channel
    let ban = match get_ban_info(cfg, ban_id)? {
        Some(b) => b,
        None => return Ok(format!("Ban #{} not found", ban_id)),
    };

    // Check permission
    if !is_admin(cfg, srv, &ban.channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    let comments = get_ban_comments(cfg, ban_id)?;

    if comments.is_empty() {
        Ok(format!("Ban #{}: No comments", ban_id))
    } else {
        let mut response = format!("Ban #{} comments:\n", ban_id);
        for comment in comments {
            response.push_str(&format!(
                "  [{}] {}: {}\n",
                comment.at, comment.oper, comment.comment
            ));
        }
        Ok(response.trim_end().to_string())
    }
}

/// Handle .affect command
pub fn handle_affect_command(
    cfg: &ServerCfg,
    srv: &Sender,
    msg: &Message,
    ban_id: i32,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    // Get the ban to check its channel
    let ban = match get_ban_info(cfg, ban_id)? {
        Some(b) => b,
        None => return Ok(format!("Ban #{} not found", ban_id)),
    };

    // Check permission
    if !is_admin(cfg, srv, &ban.channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    let affected = get_affected_users(cfg, ban_id)?;

    if affected.is_empty() {
        Ok(format!("Ban #{}: No affected users recorded", ban_id))
    } else {
        let mut response = format!("Ban #{} affected users ({}):\n", ban_id, affected.len());
        for user in affected.iter().take(10) {
            response.push_str(&format!("  {}\n", user.full_mask));
        }
        if affected.len() > 10 {
            response.push_str(&format!("  ... and {} more\n", affected.len() - 10));
        }
        Ok(response.trim_end().to_string())
    }
}

/// Handle .query command
pub fn handle_query_command(
    cfg: &ServerCfg,
    srv: &Sender,
    msg: &Message,
    pattern: &str,
    channel: Option<&str>,
    only_active: bool,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    // If channel specified, check permission for that channel
    if let Some(ch) = channel {
        if !is_admin(cfg, srv, ch, source_nick, &fullmask, "op")? {
            return Ok("Permission denied: op level required".to_string());
        }
    }

    let bans = search_bans(cfg, pattern, channel, only_active)?;

    if bans.is_empty() {
        Ok(format!("No bans found matching '{}'", pattern))
    } else {
        let mut response = format!("Found {} ban(s) matching '{}':\n", bans.len(), pattern);
        for ban in bans.iter().take(20) {
            let status = if ban.removed_at.is_some() {
                "REMOVED"
            } else {
                "ACTIVE"
            };
            response.push_str(&format!(
                "  #{}: {} {} in {} by {} [{}]\n",
                ban.id, ban.kind, ban.mask, ban.channel, ban.oper, status
            ));
        }
        if bans.len() > 20 {
            response.push_str(&format!("  ... and {} more\n", bans.len() - 20));
        }
        Ok(response.trim_end().to_string())
    }
}

/// Handle .pending command
pub fn handle_pending_command(
    cfg: &ServerCfg,
    srv: &Sender,
    msg: &Message,
    channel: Option<&str>,
    kind: Option<&str>,
    oper: Option<&str>,
    ids_only: bool,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    // If channel specified, check permission for that channel
    if let Some(ch) = channel {
        if !is_admin(cfg, srv, ch, source_nick, &fullmask, "op")? {
            return Ok("Permission denied: op level required".to_string());
        }
    }

    let bans = get_pending_bans(cfg, channel, kind, oper)?;

    if bans.is_empty() {
        Ok("No pending bans".to_string())
    } else {
        if ids_only {
            let ids: Vec<String> = bans.iter().map(|b| b.id.to_string()).collect();
            Ok(ids.join(","))
        } else {
            let mut response = format!("Pending bans ({}):\n", bans.len());
            for ban in bans.iter().take(20) {
                response.push_str(&format!(
                    "  #{}: {} {} in {} by {}\n",
                    ban.id, ban.kind, ban.mask, ban.channel, ban.oper
                ));
            }
            if bans.len() > 20 {
                response.push_str(&format!("  ... and {} more\n", bans.len() - 20));
            }
            Ok(response.trim_end().to_string())
        }
    }
}

/// Handle .check command
pub fn handle_check_command(
    cfg: &ServerCfg,
    srv: &Sender,
    msg: &Message,
    channel: &str,
    nick_or_mask: &str,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    // Check permission
    if !is_admin(cfg, srv, channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    // If it looks like a full hostmask, use it directly; otherwise look up the nick
    let hostmask = if nick_or_mask.contains('!') && nick_or_mask.contains('@') {
        nick_or_mask.to_string()
    } else {
        // Look up user's hostmask from sessions
        use schema::user_sessions::dsl;
        super::with_database(cfg, |db| {
            Ok(dsl::user_sessions
                .filter(dsl::server_addr.eq(&cfg.address))
                .filter(dsl::nick.eq(nick_or_mask))
                .select(dsl::hostmask)
                .first::<Option<String>>(db)
                .optional()?
                .flatten()
                .unwrap_or_else(|| format!("{}!*@*", nick_or_mask)))
        })?
    };

    let matching_bans = check_bans_for_user(cfg, channel, &hostmask)?;

    if matching_bans.is_empty() {
        Ok(format!("No bans match {} in {}", hostmask, channel))
    } else {
        let mut response = format!(
            "{} matches {} ban(s) in {}:\n",
            hostmask,
            matching_bans.len(),
            channel
        );
        for ban in matching_bans.iter().take(10) {
            response.push_str(&format!(
                "  #{}: {} {} by {}\n",
                ban.id, ban.kind, ban.mask, ban.oper
            ));
        }
        Ok(response.trim_end().to_string())
    }
}

/// Handle .edit command
pub fn handle_edit_command(
    cfg: &ServerCfg,
    srv: &Sender,
    msg: &Message,
    ban_ids_str: &str,
    duration_str: Option<&str>,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    // Get the channel from the first ban ID to check permissions
    let first_id: i32 = ban_ids_str
        .split(',')
        .next()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .ok_or_else(|| "Invalid ban ID".to_string())?;

    let channel = get_ban_info(cfg, first_id)?
        .ok_or_else(|| "Ban not found".to_string())?
        .channel;

    // Check permission
    if !is_admin(cfg, srv, &channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    let ids: Result<Vec<i32>> = ban_ids_str
        .split(',')
        .map(|s| {
            s.trim()
                .parse::<i32>()
                .map_err(|_| "Invalid ban ID".to_string().into())
        })
        .collect();
    let ids = ids?;

    let duration_secs = if let Some(dur_str) = duration_str {
        parse_duration(dur_str)?
    } else {
        return Ok("Must specify duration".to_string());
    };

    let updated = update_ban_duration(cfg, &ids, duration_secs)?;
    Ok(format!("Updated {} ban(s)", updated))
}

/// Handle .mark command
pub fn handle_mark_command(
    cfg: &ServerCfg,
    srv: &Sender,
    msg: &Message,
    ban_ids_str: &str,
    comment: &str,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    // Get the channel from the first ban ID to check permissions
    let first_id: i32 = ban_ids_str
        .split(',')
        .next()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .ok_or_else(|| "Invalid ban ID".to_string())?;

    let channel = get_ban_info(cfg, first_id)?
        .ok_or_else(|| "Ban not found".to_string())?
        .channel;

    // Check permission
    if !is_admin(cfg, srv, &channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    let ids: Result<Vec<i32>> = ban_ids_str
        .split(',')
        .map(|s| {
            s.trim()
                .parse::<i32>()
                .map_err(|_| "Invalid ban ID".to_string().into())
        })
        .collect();
    let ids = ids?;

    for id in &ids {
        add_ban_comment(cfg, *id, source_nick, comment)?;
    }

    Ok(format!("Added comment to {} ban(s)", ids.len()))
}

/// Handle .summary command - Show channel ban statistics
pub fn handle_summary_command(
    cfg: &ServerCfg,
    srv: &Sender,
    msg: &Message,
    channel: &str,
) -> Result<String> {
    let source_nick = msg.source_nickname().unwrap_or("unknown");
    let fullmask = msg
        .prefix
        .as_ref()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{}!*@*", source_nick));

    // Check permission
    if !is_admin(cfg, srv, channel, source_nick, &fullmask, "op")? {
        return Ok("Permission denied: op level required".to_string());
    }

    use schema::ban_entries::dsl;

    let stats = super::with_database(cfg, |db| {
        // Get active bans by type
        let now = Utc::now().to_rfc3339();

        let active_bans = dsl::ban_entries
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::channel.eq(channel))
            .filter(dsl::removed_at.is_null())
            .filter(dsl::end_at.gt(&now).or(dsl::end_at.is_null()))
            .load::<models::BanEntry>(db)?;

        let mut ban_count = 0;
        let mut quiet_count = 0;
        let mut exempt_count = 0;
        let mut invite_count = 0;

        for ban in &active_bans {
            match ban.kind.as_str() {
                "b" => ban_count += 1,
                "q" => quiet_count += 1,
                "e" => exempt_count += 1,
                "I" => invite_count += 1,
                _ => {}
            }
        }

        // Get expired but not removed bans
        let expired = dsl::ban_entries
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::channel.eq(channel))
            .filter(dsl::removed_at.is_null())
            .filter(dsl::end_at.is_not_null())
            .filter(dsl::end_at.le(&now))
            .count()
            .get_result::<i64>(db)?;

        // Get total removed bans
        let removed = dsl::ban_entries
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::channel.eq(channel))
            .filter(dsl::removed_at.is_not_null())
            .count()
            .get_result::<i64>(db)?;

        Ok((
            ban_count,
            quiet_count,
            exempt_count,
            invite_count,
            expired,
            removed,
        ))
    })?;

    let (ban_count, quiet_count, exempt_count, invite_count, expired, removed) = stats;

    Ok(format!(
        "Ban summary for {}: {} bans, {} quiets, {} exempts, {} invites | {} expired, {} removed total",
        channel, ban_count, quiet_count, exempt_count, invite_count, expired, removed
    ))
}

//
// Phase 4: Protection System
//

/// Per-user message history for protection detection
#[derive(Debug, Clone)]
#[allow(dead_code)] // Used when protection is enabled in channel config
struct UserHistory {
    messages: VecDeque<MessageEvent>,
    nicks: VecDeque<NickEvent>,
    joins: VecDeque<JoinEvent>,
    infractions: VecDeque<InfractionEvent>,
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // Used when protection is enabled in channel config
struct MessageEvent {
    content: String,
    timestamp: i64,
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // Used when protection is enabled in channel config
struct NickEvent {
    timestamp: i64,
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // Used when protection is enabled in channel config
struct JoinEvent {
    timestamp: i64,
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // Used when protection is enabled in channel config
struct InfractionEvent {
    protection_type: String,
    timestamp: i64,
}

lazy_static! {
    /// Per-channel user history tracking
    static ref PROTECTION_STATE: RwLock<HashMap<String, HashMap<String, UserHistory>>> =
        RwLock::new(HashMap::new());

    /// Per-channel mass repeat tracking
    static ref MASS_REPEAT_TRACKER: RwLock<HashMap<String, VecDeque<(String, String, i64)>>> =
        RwLock::new(HashMap::new());

    /// Per-channel attack tracking
    static ref ATTACK_TRACKER: RwLock<HashMap<String, VecDeque<i64>>> =
        RwLock::new(HashMap::new());
}

impl UserHistory {
    fn new() -> Self {
        Self {
            messages: VecDeque::new(),
            nicks: VecDeque::new(),
            joins: VecDeque::new(),
            infractions: VecDeque::new(),
        }
    }

    fn cleanup(&mut self, now: i64, window: i64) {
        self.messages.retain(|m| now - m.timestamp < window);
        self.nicks.retain(|n| now - n.timestamp < window);
        self.joins.retain(|j| now - j.timestamp < window);
        self.infractions.retain(|i| now - i.timestamp < window);
    }
}

/// Get or create user history for a channel
#[allow(dead_code)] // Used when protection is enabled in channel config
fn get_user_history(channel_key: &str, user_mask: &str) -> UserHistory {
    let mut state = PROTECTION_STATE.write().unwrap();
    let channel_state = state
        .entry(channel_key.to_string())
        .or_insert_with(HashMap::new);
    channel_state
        .entry(user_mask.to_string())
        .or_insert_with(UserHistory::new)
        .clone()
}

/// Update user history for a channel
#[allow(dead_code)] // Used when protection is enabled in channel config
fn update_user_history(channel_key: &str, user_mask: &str, history: UserHistory) {
    let mut state = PROTECTION_STATE.write().unwrap();
    let channel_state = state
        .entry(channel_key.to_string())
        .or_insert_with(HashMap::new);
    channel_state.insert(user_mask.to_string(), history);
}

/// Check flood protection (N messages in M seconds)
#[allow(dead_code)] // Used when protection is enabled in channel config
fn check_flood(
    cfg: &ServerCfg,
    channel: &str,
    user_mask: &str,
    protection: &crate::config::FloodProtection,
) -> Option<String> {
    let channel_key = format!("{}:{}", cfg.address, channel);
    let mut history = get_user_history(&channel_key, user_mask);
    let now = Utc::now().timestamp();

    history.cleanup(now, protection.seconds as i64 * 2);

    if history.messages.len() >= protection.messages as usize {
        return Some(format!(
            "Flood: {} messages in {} seconds",
            history.messages.len(),
            protection.seconds
        ));
    }

    None
}

/// Check low flood protection (slower flood detection)
#[allow(dead_code)] // Used when protection is enabled in channel config
fn check_low_flood(
    cfg: &ServerCfg,
    channel: &str,
    user_mask: &str,
    protection: &crate::config::LowFloodProtection,
) -> Option<String> {
    let channel_key = format!("{}:{}", cfg.address, channel);
    let mut history = get_user_history(&channel_key, user_mask);
    let now = Utc::now().timestamp();

    history.cleanup(now, protection.seconds as i64 * 2);

    if history.messages.len() >= protection.messages as usize {
        return Some(format!(
            "Low flood: {} messages in {} seconds",
            history.messages.len(),
            protection.seconds
        ));
    }

    None
}

/// Check repeat protection (similar messages)
#[allow(dead_code)] // Used when protection is enabled in channel config
fn check_repeat(
    cfg: &ServerCfg,
    channel: &str,
    user_mask: &str,
    message: &str,
    protection: &crate::config::RepeatProtection,
) -> Option<String> {
    let channel_key = format!("{}:{}", cfg.address, channel);
    let mut history = get_user_history(&channel_key, user_mask);
    let now = Utc::now().timestamp();

    history.cleanup(now, protection.seconds as i64 * 2);

    // Count similar messages (simple similarity check)
    let similar_count = history
        .messages
        .iter()
        .filter(|m| now - m.timestamp < protection.seconds as i64)
        .filter(|m| messages_similar(&m.content, message))
        .count();

    if similar_count >= (protection.messages as usize - 1) {
        return Some(format!(
            "Repeat: {} similar messages in {} seconds",
            similar_count + 1,
            protection.seconds
        ));
    }

    None
}

/// Check if two messages are similar (simple check)
fn messages_similar(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }

    // Simple Levenshtein distance check
    let len_a = a.len();
    let len_b = b.len();

    if len_a == 0 || len_b == 0 {
        return false;
    }

    let max_len = len_a.max(len_b);
    let distance = levenshtein_distance(a, b);

    // Consider similar if edit distance is less than 20% of max length
    (distance as f64) / (max_len as f64) < 0.2
}

/// Simple Levenshtein distance implementation
fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let a_len = a_chars.len();
    let b_len = b_chars.len();

    if a_len == 0 {
        return b_len;
    }
    if b_len == 0 {
        return a_len;
    }

    let mut prev_row: Vec<usize> = (0..=b_len).collect();
    let mut curr_row = vec![0; b_len + 1];

    for i in 1..=a_len {
        curr_row[0] = i;
        for j in 1..=b_len {
            let cost = if a_chars[i - 1] == b_chars[j - 1] {
                0
            } else {
                1
            };
            curr_row[j] = (curr_row[j - 1] + 1)
                .min(prev_row[j] + 1)
                .min(prev_row[j - 1] + cost);
        }
        std::mem::swap(&mut prev_row, &mut curr_row);
    }

    prev_row[b_len]
}

/// Check mass repeat protection (multiple users sending similar messages)
#[allow(dead_code)] // Used when protection is enabled in channel config
fn check_mass_repeat(
    cfg: &ServerCfg,
    channel: &str,
    user_mask: &str,
    message: &str,
    protection: &crate::config::MassRepeatProtection,
) -> Option<String> {
    let channel_key = format!("{}:{}", cfg.address, channel);
    let now = Utc::now().timestamp();

    let mut tracker = MASS_REPEAT_TRACKER.write().unwrap();
    let events = tracker
        .entry(channel_key.clone())
        .or_insert_with(VecDeque::new);

    // Cleanup old events
    events.retain(|(_, _, ts)| now - *ts < (protection.seconds as i64 * 2));

    // Add current message
    events.push_back((user_mask.to_string(), message.to_string(), now));

    // Count similar messages from different users
    let mut user_messages: HashMap<String, Vec<String>> = HashMap::new();
    for (user, msg, ts) in events.iter() {
        if now - *ts < protection.seconds as i64 {
            user_messages
                .entry(user.clone())
                .or_insert_with(Vec::new)
                .push(msg.clone());
        }
    }

    // Find messages that appear across multiple users
    for (_, messages) in user_messages.iter() {
        for msg in messages {
            let similar_users = user_messages
                .iter()
                .filter(|(_, msgs)| msgs.iter().any(|m| messages_similar(m, msg)))
                .count();

            if similar_users >= protection.users as usize {
                return Some(format!(
                    "Mass repeat: {} users sending similar messages",
                    similar_users
                ));
            }
        }
    }

    None
}

/// Check capslock protection (excessive UPPERCASE)
fn check_capslock(message: &str, protection: &crate::config::CapslockProtection) -> Option<String> {
    if message.len() < protection.min_length as usize {
        return None;
    }

    let uppercase_count = message.chars().filter(|c| c.is_uppercase()).count();
    let letter_count = message.chars().filter(|c| c.is_alphabetic()).count();

    if letter_count == 0 {
        return None;
    }

    let percent = (uppercase_count * 100) / letter_count;

    if percent >= protection.percent as usize {
        return Some(format!("Capslock: {}% uppercase", percent));
    }

    None
}

/// Check hilight protection (mentioning too many nicks)
#[allow(dead_code)]
fn check_hilight(
    message: &str,
    channel_nicks: &[String],
    protection: &crate::config::HilightProtection,
) -> Option<String> {
    let message_lower = message.to_lowercase();
    let mentioned = channel_nicks
        .iter()
        .filter(|nick| message_lower.contains(&nick.to_lowercase()))
        .count();

    if mentioned >= protection.nicks as usize {
        return Some(format!("Hilight: mentioned {} nicks", mentioned));
    }

    None
}

/// Check CTCP protection
fn check_ctcp(message: &str, _protection: &crate::config::CtcpProtection) -> Option<String> {
    if message.starts_with('\x01') && message.ends_with('\x01') {
        return Some("CTCP to channel".to_string());
    }
    None
}

/// Apply protection action
#[allow(dead_code)] // Used when protection is enabled in channel config
fn apply_protection_action(
    cfg: &ServerCfg,
    srv: &Sender,
    channel: &str,
    user_mask: &str,
    action: &str,
    duration_str: &str,
    reason: &str,
) -> Result<()> {
    let duration_secs = parse_duration(duration_str)?;

    match action {
        "ban" => {
            add_ban(
                cfg,
                srv,
                channel,
                "b",
                user_mask,
                "ChanTracker",
                duration_secs,
                Some(reason),
            )?;
        }
        "quiet" => {
            add_ban(
                cfg,
                srv,
                channel,
                "q",
                user_mask,
                "ChanTracker",
                duration_secs,
                Some(reason),
            )?;
        }
        "kick" => {
            let nick = user_mask.split('!').next().unwrap_or(user_mask);
            let cmd = Command::new("KICK", vec![channel, nick, reason])
                .map_err(|e| format!("Failed to create KICK command: {:?}", e))?;
            srv.send(cmd)?;

            // Send log notification for kick
            let log_msg = format!(
                "[{}] {} kicked by ChanTracker - {}",
                channel, user_mask, reason
            );
            send_log_notification(cfg, srv, channel, &log_msg);
        }
        _ => {}
    }

    // Log to protection_log
    log_protection(cfg, channel, user_mask, reason)?;

    Ok(())
}

/// Log protection trigger to database
#[allow(dead_code)] // Used when protection is enabled in channel config
fn log_protection(
    cfg: &ServerCfg,
    channel: &str,
    user_mask: &str,
    protection_type: &str,
) -> Result<()> {
    use schema::protection_log::dsl;

    let now = Utc::now().to_rfc3339();
    let nick = user_mask.split('!').next().unwrap_or(user_mask);

    let new_log = models::NewProtectionLog {
        server_addr: &cfg.address,
        channel,
        nick,
        hostmask: Some(user_mask),
        protection_type,
        message: None,
        at: &now,
    };

    super::with_database(cfg, |db| {
        diesel::insert_into(dsl::protection_log)
            .values(&new_log)
            .execute(db)?;
        Ok(())
    })
}

/// Record user infraction
#[allow(dead_code)] // Used when protection is enabled in channel config
fn record_infraction(cfg: &ServerCfg, channel: &str, user_mask: &str, protection_type: &str) {
    let channel_key = format!("{}:{}", cfg.address, channel);
    let mut history = get_user_history(&channel_key, user_mask);
    let now = Utc::now().timestamp();

    history.infractions.push_back(InfractionEvent {
        protection_type: protection_type.to_string(),
        timestamp: now,
    });

    update_user_history(&channel_key, user_mask, history);
}

/// Check bad user protection (repeated infractions)
#[allow(dead_code)] // Used when protection is enabled in channel config
fn check_bad_user(
    cfg: &ServerCfg,
    channel: &str,
    user_mask: &str,
    protection: &crate::config::BadUserProtection,
) -> Option<String> {
    let channel_key = format!("{}:{}", cfg.address, channel);
    let mut history = get_user_history(&channel_key, user_mask);
    let now = Utc::now().timestamp();

    history.cleanup(now, protection.seconds as i64 * 2);

    let recent_infractions = history
        .infractions
        .iter()
        .filter(|i| now - i.timestamp < protection.seconds as i64)
        .count();

    if recent_infractions >= protection.infractions as usize {
        return Some(format!(
            "Bad user: {} infractions in {} seconds",
            recent_infractions, protection.seconds
        ));
    }

    None
}

/// Track attack (multiple users triggering protections)
#[allow(dead_code)] // Used when protection is enabled in channel config
fn track_attack(cfg: &ServerCfg, channel: &str) {
    let channel_key = format!("{}:{}", cfg.address, channel);
    let now = Utc::now().timestamp();

    let mut tracker = ATTACK_TRACKER.write().unwrap();
    let events = tracker.entry(channel_key).or_insert_with(VecDeque::new);
    events.push_back(now);
}

/// Check attack protection (coordinated attack)
#[allow(dead_code)] // Used when protection is enabled in channel config
fn check_attack(
    cfg: &ServerCfg,
    channel: &str,
    protection: &crate::config::AttackProtection,
) -> Option<String> {
    let channel_key = format!("{}:{}", cfg.address, channel);
    let now = Utc::now().timestamp();

    let mut tracker = ATTACK_TRACKER.write().unwrap();
    let events = tracker.entry(channel_key).or_insert_with(VecDeque::new);

    // Cleanup
    events.retain(|ts| now - *ts < (protection.seconds as i64 * 2));

    let recent_attacks = events
        .iter()
        .filter(|ts| now - **ts < protection.seconds as i64)
        .count();

    if recent_attacks >= protection.users as usize {
        return Some(format!(
            "Attack: {} protection triggers in {} seconds",
            recent_attacks, protection.seconds
        ));
    }

    None
}

/// Apply attack protection action (usually mode changes)
#[allow(dead_code)] // Used when protection is enabled in channel config
fn apply_attack_action(srv: &Sender, channel: &str, action: &str) -> Result<()> {
    // Parse action like "mode +i" or "mode +r"
    if action.starts_with("mode ") {
        let mode_str = action.strip_prefix("mode ").unwrap_or(action);
        let cmd = Command::new("MODE", vec![channel, mode_str])
            .map_err(|e| format!("Failed to create MODE command: {:?}", e))?;
        srv.send(cmd)?;
    }

    Ok(())
}

/// Run all protection checks on a message
#[allow(dead_code)] // Used when protection is enabled in channel config
pub fn run_protection_checks(
    cfg: &ServerCfg,
    srv: &Sender,
    channel: &str,
    user_mask: &str,
    message: &str,
    protection_cfg: &crate::config::ProtectionConfig,
) -> Result<()> {
    use chrono::Utc;

    let channel_key = format!("{}:{}", cfg.address, channel);
    let now = Utc::now().timestamp();

    // Add message to history
    let mut history = get_user_history(&channel_key, user_mask);
    history.messages.push_back(MessageEvent {
        content: message.to_string(),
        timestamp: now,
    });
    update_user_history(&channel_key, user_mask, history.clone());

    let mut triggered = false;

    // Check flood
    if let Some(ref flood) = protection_cfg.flood {
        if let Some(reason) = check_flood(cfg, channel, user_mask, flood) {
            apply_protection_action(
                cfg,
                srv,
                channel,
                user_mask,
                &flood.action,
                &flood.duration,
                &reason,
            )?;
            record_infraction(cfg, channel, user_mask, "flood");
            triggered = true;
        }
    }

    // Check low flood
    if let Some(ref low_flood) = protection_cfg.low_flood {
        if let Some(reason) = check_low_flood(cfg, channel, user_mask, low_flood) {
            apply_protection_action(
                cfg,
                srv,
                channel,
                user_mask,
                &low_flood.action,
                &low_flood.duration,
                &reason,
            )?;
            record_infraction(cfg, channel, user_mask, "low_flood");
            triggered = true;
        }
    }

    // Check repeat
    if let Some(ref repeat) = protection_cfg.repeat {
        if let Some(reason) = check_repeat(cfg, channel, user_mask, message, repeat) {
            apply_protection_action(
                cfg,
                srv,
                channel,
                user_mask,
                &repeat.action,
                &repeat.duration,
                &reason,
            )?;
            record_infraction(cfg, channel, user_mask, "repeat");
            triggered = true;
        }
    }

    // Check mass repeat
    if let Some(ref mass_repeat) = protection_cfg.mass_repeat {
        if let Some(reason) = check_mass_repeat(cfg, channel, user_mask, message, mass_repeat) {
            apply_protection_action(
                cfg,
                srv,
                channel,
                user_mask,
                &mass_repeat.action,
                &mass_repeat.duration,
                &reason,
            )?;
            record_infraction(cfg, channel, user_mask, "mass_repeat");
            triggered = true;
        }
    }

    // Check capslock
    if let Some(ref capslock) = protection_cfg.capslock {
        if let Some(reason) = check_capslock(message, capslock) {
            apply_protection_action(
                cfg,
                srv,
                channel,
                user_mask,
                &capslock.action,
                &capslock.duration,
                &reason,
            )?;
            record_infraction(cfg, channel, user_mask, "capslock");
            triggered = true;
        }
    }

    // Check CTCP
    if let Some(ref ctcp) = protection_cfg.ctcp {
        if let Some(reason) = check_ctcp(message, ctcp) {
            apply_protection_action(
                cfg,
                srv,
                channel,
                user_mask,
                &ctcp.action,
                &ctcp.duration,
                &reason,
            )?;
            record_infraction(cfg, channel, user_mask, "ctcp");
            triggered = true;
        }
    }

    // Check bad user (after recording other infractions)
    if let Some(ref bad_user) = protection_cfg.bad_user {
        if let Some(reason) = check_bad_user(cfg, channel, user_mask, bad_user) {
            apply_protection_action(
                cfg,
                srv,
                channel,
                user_mask,
                &bad_user.action,
                &bad_user.duration,
                &reason,
            )?;
            triggered = true;
        }
    }

    // Track attack if any protection triggered
    if triggered {
        track_attack(cfg, channel);

        // Check for coordinated attack
        if let Some(ref attack) = protection_cfg.attack {
            if let Some(_reason) = check_attack(cfg, channel, attack) {
                apply_attack_action(srv, channel, &attack.action)?;
            }
        }
    }

    Ok(())
}

//
// Module Interface Functions
//

/// Initialize the module (called at startup)
pub fn init(_cfg: &Config, _log: &Logger) -> Result<()> {
    // Phase 2: Load pending state from database if needed
    Ok(())
}

/// Spawn background task for ban expiration checking
pub fn spawn_task(cfg: Arc<ServerCfg>, srv: Sender, log: Logger) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(5));

            // Check for expired bans
            if let Err(e) = check_and_remove_expired_bans(&cfg, &srv, &log) {
                warn!(log, "Error checking expired bans: {:?}", e);
            }
        }
    });
}

#[allow(dead_code)]
fn get_ban_reason(cfg: &ServerCfg, ban_id: i32) -> String {
    use schema::ban_comments::dsl;

    let comments: Vec<String> = super::with_database(cfg, |db| {
        Ok(dsl::ban_comments
            .filter(dsl::ban_id.eq(ban_id))
            .order_by(dsl::id.asc())
            .select(dsl::comment)
            .load::<String>(db)
            .unwrap_or_default())
    })
    .unwrap_or_default();

    for comment in comments {
        if !comment.contains("was forever, now expires at") {
            return comment;
        }
    }
    "No reason".to_string()
}

/// Check for expired bans and remove them from IRC
fn check_and_remove_expired_bans(cfg: &ServerCfg, srv: &Sender, log: &Logger) -> Result<()> {
    use schema::ban_entries::dsl;

    let now = Utc::now().to_rfc3339();

    let expired_bans = super::with_database(cfg, |db| {
        Ok(dsl::ban_entries
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::removed_at.is_null())
            .filter(dsl::end_at.is_not_null())
            .filter(dsl::end_at.le(&now))
            .load::<models::BanEntry>(db)?)
    })?;

    for ban in expired_bans {
        debug!(
            log,
            "Expiring ban {}: {} {} in {}", ban.id, ban.kind, ban.mask, ban.channel
        );

        // Remove from IRC
        let mode_str = match ban.kind.as_str() {
            "b" => "-b",
            "q" => "-q",
            "e" => "-e",
            "I" => "-I",
            _ => "-b",
        };

        if let Err(e) = (|| -> Result<()> {
            let cmd = Command::new("MODE", vec![&ban.channel, mode_str, &ban.mask])
                .map_err(|e| format!("Failed to create MODE command: {:?}", e))?;
            srv.send(cmd)?;
            Ok(())
        })() {
            warn!(log, "Failed to remove expired ban {}: {:?}", ban.id, e);
        }

        // Mark as removed in database
        if let Err(e) = super::with_database(cfg, |db| {
            diesel::update(dsl::ban_entries.filter(dsl::id.eq(ban.id)))
                .set((
                    dsl::removed_at.eq(&now),
                    dsl::removed_by.eq("ChanTracker (expired)"),
                ))
                .execute(db)?;
            Ok(())
        }) {
            warn!(log, "Failed to mark ban {} as removed: {:?}", ban.id, e);
        } else {
            // Send log notification for expired ban
            let kind_name = match ban.kind.as_str() {
                "b" => "Ban",
                "q" => "Quiet",
                "e" => "Exempt",
                "I" => "Invite",
                _ => "Ban",
            };
            let log_msg = format!(
                "[{}] {} expired on {} (ID: {})",
                ban.channel, kind_name, ban.mask, ban.id
            );
            send_log_notification(cfg, srv, &ban.channel, &log_msg);
        }
    }

    Ok(())
}

/// Handle incoming PRIVMSG (placeholder for future message-based features)
#[allow(dead_code)] // Reserved for future use
pub fn handle_message(
    _cfg: &ServerCfg,
    _srv: &Sender,
    _log: &Logger,
    _msg: &Message,
) -> Result<()> {
    // Placeholder function reserved for future message-based features
    // Currently all message handling is done via command dispatcher in modules/mod.rs
    Ok(())
}

//
// Tests
//

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_duration() {
        assert_eq!(parse_duration("1h").unwrap(), 3600);
        assert_eq!(parse_duration("1h30m").unwrap(), 5400);
        assert_eq!(parse_duration("1d").unwrap(), 86400);
        assert_eq!(parse_duration("1w").unwrap(), 604800);
        assert_eq!(parse_duration("1y").unwrap(), 31536000);
        assert_eq!(parse_duration("0s").unwrap(), 0);
        assert_eq!(parse_duration("-1").unwrap(), -1); // permanent

        assert!(parse_duration("invalid").is_err());
        assert!(parse_duration("1x").is_err());
    }

    #[test]
    fn test_wildcard_match() {
        assert!(wildcard_match("test", "test"));
        assert!(wildcard_match("te*", "test"));
        assert!(wildcard_match("*st", "test"));
        assert!(wildcard_match("t?st", "test"));
        assert!(wildcard_match("*", "anything"));
        assert!(!wildcard_match("foo", "bar"));
    }

    #[test]
    fn test_extract_parts() {
        let fullmask = "nick!user@host.example.com";
        assert_eq!(extract_nick(fullmask), "nick");
        assert_eq!(extract_user(fullmask), "user");
        assert_eq!(extract_host(fullmask), "host.example.com");
    }

    #[test]
    fn test_match_hostmask() {
        assert!(match_hostmask("*!*@*", "nick!user@host"));
        assert!(match_hostmask("nick!*@*", "nick!user@host"));
        assert!(match_hostmask(
            "*!*@*.example.com",
            "nick!user@host.example.com"
        ));
        assert!(match_hostmask("NICK!*@*", "nick!user@host")); // Case insensitive nick
        assert!(!match_hostmask("othernick!*@*", "nick!user@host"));
    }

    #[test]
    fn test_match_cidr_ipv4() {
        // Valid IPv4 CIDR matches
        assert!(match_cidr("*!*@192.168.1.0/24", "nick!user@192.168.1.100").unwrap());
        assert!(match_cidr("*!*@192.168.1.0/24", "nick!user@192.168.1.1").unwrap());
        assert!(match_cidr("*!*@192.168.1.0/24", "nick!user@192.168.1.255").unwrap());
        assert!(!match_cidr("*!*@192.168.1.0/24", "nick!user@192.168.2.1").unwrap());
        assert!(!match_cidr("*!*@192.168.1.0/24", "nick!user@10.0.0.1").unwrap());

        // /32 exact match
        assert!(match_cidr("*!*@192.168.1.100/32", "nick!user@192.168.1.100").unwrap());
        assert!(!match_cidr("*!*@192.168.1.100/32", "nick!user@192.168.1.101").unwrap());

        // /16 larger subnet
        assert!(match_cidr("*!*@192.168.0.0/16", "nick!user@192.168.1.100").unwrap());
        assert!(match_cidr("*!*@192.168.0.0/16", "nick!user@192.168.255.255").unwrap());
        assert!(!match_cidr("*!*@192.168.0.0/16", "nick!user@192.169.0.1").unwrap());
    }

    #[test]
    fn test_match_cidr_ipv6() {
        // Valid IPv6 CIDR matches
        assert!(match_cidr("*!*@2001:db8::/32", "nick!user@2001:db8::1").unwrap());
        assert!(match_cidr("*!*@2001:db8::/32", "nick!user@2001:db8:ffff::1").unwrap());
        assert!(!match_cidr("*!*@2001:db8::/32", "nick!user@2001:db9::1").unwrap());

        // /64 subnet
        assert!(match_cidr("*!*@2001:db8:1::/64", "nick!user@2001:db8:1::100").unwrap());
        assert!(!match_cidr("*!*@2001:db8:1::/64", "nick!user@2001:db8:2::100").unwrap());
    }

    #[test]
    fn test_match_cidr_invalid() {
        // Invalid CIDR patterns should return error or false
        assert!(
            match_cidr("*!*@192.168.1.0/33", "nick!user@192.168.1.100").is_err()
                || !match_cidr("*!*@192.168.1.0/33", "nick!user@192.168.1.100").unwrap()
        );
        assert!(
            match_cidr("*!*@invalid/24", "nick!user@192.168.1.100").is_err()
                || !match_cidr("*!*@invalid/24", "nick!user@192.168.1.100").unwrap()
        );
        assert!(!match_cidr("*!*@192.168.1.0", "nick!user@hostname").unwrap());
    }

    #[test]
    fn test_levenshtein_distance() {
        assert_eq!(levenshtein_distance("", ""), 0);
        assert_eq!(levenshtein_distance("abc", "abc"), 0);
        assert_eq!(levenshtein_distance("abc", "ab"), 1);
        assert_eq!(levenshtein_distance("abc", "abcd"), 1);
        assert_eq!(levenshtein_distance("abc", "def"), 3);
        assert_eq!(levenshtein_distance("kitten", "sitting"), 3);
        assert_eq!(levenshtein_distance("saturday", "sunday"), 3);
    }

    #[test]
    fn test_messages_similar() {
        // Exact matches
        assert!(messages_similar("hello", "hello"));

        // Similar messages (< 20% difference)
        assert!(messages_similar("hello world", "hello world!"));
        assert!(messages_similar("test message", "test messag"));

        // Different messages (>= 20% difference)
        assert!(!messages_similar("hello", "goodbye"));
        assert!(!messages_similar("short", "a very long message"));

        // Empty strings - both empty is considered "similar" (distance 0)
        // But comparing empty to non-empty returns false
        assert!(!messages_similar("test", ""));
        assert!(!messages_similar("", "test"));
    }

    #[test]
    fn test_check_capslock() {
        use crate::config::CapslockProtection;

        let protection = CapslockProtection {
            percent: 50,
            min_length: 10,
            action: "quiet".to_string(),
            duration: "10m".to_string(),
        };

        // Should trigger
        assert!(check_capslock("HELLO WORLD TEST", &protection).is_some());
        assert!(check_capslock("THIS IS ALL CAPS", &protection).is_some());

        // Should not trigger - below min_length
        assert!(check_capslock("HELLO", &protection).is_none());

        // Should not trigger - below percent threshold
        assert!(check_capslock("hello world test", &protection).is_none());
        assert!(check_capslock("Hello World Test", &protection).is_none());

        // Should not trigger - no letters
        assert!(check_capslock("12345678901234567890", &protection).is_none());
    }

    #[test]
    fn test_check_ctcp() {
        use crate::config::CtcpProtection;

        let protection = CtcpProtection {
            action: "kick".to_string(),
            duration: "1h".to_string(),
        };

        // Should trigger
        assert!(check_ctcp("\x01ACTION does something\x01", &protection).is_some());
        assert!(check_ctcp("\x01VERSION\x01", &protection).is_some());

        // Should not trigger
        assert!(check_ctcp("normal message", &protection).is_none());
        assert!(check_ctcp("\x01incomplete", &protection).is_none());
        assert!(check_ctcp("incomplete\x01", &protection).is_none());
    }

    #[test]
    fn test_check_hilight() {
        use crate::config::HilightProtection;

        let protection = HilightProtection {
            nicks: 3,
            action: "quiet".to_string(),
            duration: "15m".to_string(),
        };

        let channel_nicks = vec![
            "alice".to_string(),
            "bob".to_string(),
            "charlie".to_string(),
            "david".to_string(),
        ];

        // Should trigger - mentions 3+ nicks
        assert!(check_hilight("hey alice bob charlie", &channel_nicks, &protection).is_some());
        assert!(check_hilight("Alice, Bob, Charlie, David", &channel_nicks, &protection).is_some());

        // Should not trigger - mentions < 3 nicks
        assert!(check_hilight("hey alice bob", &channel_nicks, &protection).is_none());
        assert!(check_hilight("hello alice", &channel_nicks, &protection).is_none());
        assert!(check_hilight("no mentions here", &channel_nicks, &protection).is_none());
    }

    #[test]
    fn test_parse_duration_edge_cases() {
        // Multiple units
        assert_eq!(
            parse_duration("1y2w3d4h5m6s").unwrap(),
            31536000 + 1209600 + 259200 + 14400 + 300 + 6
        );

        // Whitespace handling
        assert_eq!(parse_duration(" 1h ").unwrap(), 3600);

        // Note: parser does not accept spaces between units
        // This is expected behavior - each unit must be contiguous

        // Zero values
        assert_eq!(parse_duration("0y0w0d0h0m0s").unwrap(), 0);

        // Large values
        assert_eq!(parse_duration("100y").unwrap(), 3153600000);

        // Permanent ban
        assert_eq!(parse_duration("-1").unwrap(), 3153600000);

        // Empty string is treated as 0 (immediate)
        assert_eq!(parse_duration("").unwrap(), 0);

        // Invalid inputs
        assert!(parse_duration("abc").is_err());
        assert!(parse_duration("1z").is_err());
        assert!(parse_duration("1h2x3m").is_err());
    }

    #[test]
    fn test_wildcard_match_special_chars() {
        // Question mark matches single character
        assert!(wildcard_match("t?st", "test"));
        assert!(wildcard_match("t?st", "tast"));
        assert!(!wildcard_match("t?st", "toast"));

        // Star matches multiple characters
        assert!(wildcard_match("t*t", "test"));
        assert!(wildcard_match("t*t", "tt"));
        assert!(wildcard_match("t*t", "toast"));

        // Combined wildcards
        assert!(wildcard_match("*test*", "this is a test message"));
        assert!(wildcard_match("te??", "test"));
        assert!(!wildcard_match("te??", "te"));

        // Edge cases
        assert!(wildcard_match("*", ""));
        assert!(wildcard_match("", ""));
        assert!(!wildcard_match("", "test"));
    }

    #[test]
    fn test_match_hostmask_with_wildcards() {
        // Nick wildcards
        assert!(match_hostmask("*!user@host", "alice!user@host"));
        assert!(match_hostmask("ali*!user@host", "alice!user@host"));
        assert!(match_hostmask("a?ice!user@host", "alice!user@host"));

        // User wildcards
        assert!(match_hostmask("nick!*@host", "nick!user@host"));
        assert!(match_hostmask("nick!~*@host", "nick!~user@host"));

        // Host wildcards
        assert!(match_hostmask(
            "nick!user@*.example.com",
            "nick!user@host.example.com"
        ));
        assert!(match_hostmask(
            "nick!user@*.example.com",
            "nick!user@subdomain.example.com"
        ));
        assert!(!match_hostmask(
            "nick!user@*.example.com",
            "nick!user@example.org"
        ));

        // Multiple wildcards
        assert!(match_hostmask(
            "*!*@*.example.*",
            "alice!user@host.example.com"
        ));
        assert!(match_hostmask(
            "*!*@*.example.*",
            "bob!admin@server.example.org"
        ));
    }

    #[test]
    fn test_match_hostmask_case_sensitivity() {
        // Nick should be case-insensitive
        assert!(match_hostmask("ALICE!user@host", "alice!user@host"));
        assert!(match_hostmask("alice!user@host", "ALICE!user@host"));
        assert!(match_hostmask("AlIcE!user@host", "aLiCe!user@host"));

        // User and host should be case-sensitive
        assert!(!match_hostmask("nick!USER@host", "nick!user@host"));
        assert!(!match_hostmask("nick!user@HOST", "nick!user@host"));
    }

    #[test]
    fn test_extract_parts_edge_cases() {
        // Incomplete masks
        assert_eq!(extract_nick("nick"), "nick");
        assert_eq!(extract_nick("nick!user"), "nick");
        assert_eq!(extract_nick("!user@host"), "");

        assert_eq!(extract_user("nick!user@host"), "user");
        assert_eq!(extract_user("nick"), "");
        assert_eq!(extract_user("!user@host"), "user");

        assert_eq!(extract_host("nick!user@host"), "host");
        assert_eq!(extract_host("nick"), "");
        assert_eq!(extract_host("nick!user"), "");

        // With wildcards
        assert_eq!(extract_nick("*!*@*"), "*");
        assert_eq!(extract_user("*!*@*"), "*");
        assert_eq!(extract_host("*!*@*"), "*");
    }

    #[test]
    fn test_match_account() {
        // Account bans should match account field
        assert!(match_account("alice", "alice"));
        assert!(match_account("alice", "ALICE")); // Case insensitive
        assert!(match_account("ALICE", "alice")); // Case insensitive reverse
        assert!(!match_account("alice", "bob"));

        // Account wildcards
        assert!(match_account("ali*", "alice"));
        assert!(match_account("*ice", "alice"));
        assert!(match_account("*", "anyone"));
        assert!(match_account("a?ice", "alice"));
    }

    #[test]
    fn test_duration_calculations() {
        // Test specific time calculations
        let one_hour = 3600;
        let one_day = 86400;
        let one_week = 604800;
        let one_year = 31536000;

        assert_eq!(parse_duration("1h").unwrap(), one_hour);
        assert_eq!(parse_duration("24h").unwrap(), one_day);
        assert_eq!(parse_duration("1d").unwrap(), one_day);
        assert_eq!(parse_duration("7d").unwrap(), one_week);
        assert_eq!(parse_duration("1w").unwrap(), one_week);
        assert_eq!(parse_duration("52w").unwrap(), 52 * one_week); // 52 weeks != 365 days
        assert_eq!(parse_duration("365d").unwrap(), one_year);

        // Complex combinations
        assert_eq!(parse_duration("1d12h").unwrap(), one_day + (one_hour * 12));
        assert_eq!(parse_duration("1w1d").unwrap(), one_week + one_day);
    }

    #[test]
    fn test_account_owner_format() {
        // Test that owner entries can be account format
        assert!("$a:alice".starts_with("$a:"));
        assert_eq!(&"$a:alice"[3..], "alice");

        assert!(!"nick1".starts_with("$a:"));

        // Test account pattern matching
        assert!(match_account("alice", "alice"));
        assert!(match_account("ali*", "alice"));
        assert!(!match_account("bob", "alice"));
    }
}

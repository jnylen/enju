// Copyright (C) 2017  ParadoxSpiral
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

use diesel::sqlite::SqliteConnection;
use diesel::Connection;
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use irc::client::prelude::*;
use irc::client::Sender;
use parking_lot::{Mutex, RwLock, RwLockWriteGuard};
use rand::{seq::SliceRandom, thread_rng};
use rayon::prelude::*;
use regex::Regex;
use reqwest::Url;
use shlex;
use slog::Logger;
use unicode_segmentation::UnicodeSegmentation;

use std::collections::{HashMap, HashSet};
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::config::{Config, ServerCfg};
use crate::errors::*;

mod aotw;
mod chantracker;
mod currency;
mod ddg;
mod eightball;
mod help;
mod hotw;
mod imdb;
mod mal;
mod motw;
mod np;
mod openrouter;
mod ping;
mod quote;
mod seen;
mod tell;
mod time;
pub mod url;
mod weather;

// The spec does not define a limit, but it's 500b in most cases. However, the server may
// add crap to your message, you cannot know. Hopefully 30b is enough..
const MESSAGE_BYTES_LIMIT: usize = 470;

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!();

lazy_static! {
    pub(crate) static ref LOCATION_CACHE: RwLock<HashMap<(String, String), String>> =
        RwLock::new(HashMap::new());
    pub(crate) static ref LISTENBRAINZ_CACHE: RwLock<HashMap<(String, String), String>> =
        RwLock::new(HashMap::new());
    static ref HOSTNAMES: RwLock<HashMap<String, String>> = RwLock::new(HashMap::new());
    static ref TOPICS: RwLock<HashMap<String, HashMap<String, String>>> =
        RwLock::new(HashMap::new());
    static ref LAST_MESSAGE: AtomicBool = AtomicBool::new(false);
    static ref TOPIC_INITIALIZED: RwLock<HashMap<String, HashSet<String>>> =
        RwLock::new(HashMap::new());
    static ref RECENT_TOPIC_CHANGE: RwLock<HashMap<(String, String), (String, bool)>> =
        RwLock::new(HashMap::new());
}

pub fn init(cfg: &Config, log: &Logger) -> Result<()> {
    for srv in &cfg.servers {
        with_database(srv, |_| Ok(()))?;
    }
    chantracker::init(cfg, log)?;
    tell::init(cfg, log)?;
    weather::init(cfg, log)?;
    np::init(cfg, log)
}

pub fn spawn_tasks(cfg: Arc<ServerCfg>, srv: Sender, log: Logger) {
    aotw::spawn_task(cfg.clone(), srv.clone(), log.clone());
    chantracker::spawn_task(cfg.clone(), srv.clone(), log.clone());
    motw::spawn_task(cfg.clone(), srv.clone(), log.clone());
    hotw::spawn_task(cfg, srv, log);
}

pub fn get_topic(cfg: &ServerCfg, channel: &str) -> Option<String> {
    TOPICS
        .read()
        .get(&cfg.address)
        .and_then(|m| m.get(channel).cloned())
}

fn is_topic_initialized(server_addr: &str, channel: &str) -> bool {
    TOPIC_INITIALIZED
        .read()
        .get(server_addr)
        .map(|set| set.contains(channel))
        .unwrap_or(false)
}

fn mark_topic_initialized(server_addr: &str, channel: &str) {
    TOPIC_INITIALIZED
        .write()
        .entry(server_addr.to_string())
        .or_insert_with(HashSet::new)
        .insert(channel.to_string());
}

fn send_topic_log_notification(
    cfg: &ServerCfg,
    srv: &Sender,
    channel: &str,
    changed_by: &str,
    topic: &str,
) {
    if let Some(channel_cfg) = cfg.channels.iter().find(|c| c.name == channel) {
        if let Some(ref log_channel) = channel_cfg.log_channel {
            let topic_display = if topic.is_empty() { "(cleared)" } else { topic };
            let log_msg = format!(
                "[{}] Topic changed by {} - {}",
                channel, changed_by, topic_display
            );
            let _ = srv.send_privmsg(log_channel, &log_msg);
        }
    }
}

pub fn handle(
    cfg: &ServerCfg,
    srv: &Sender,
    log: &Logger,
    msg: &Message,
    command_modifier: char,
    command_modifier2: char,
) -> Result<()> {
    match msg.command {
        // Currently uninteresting messages
        Command::NOTICE(..)
        | Command::Response(Response::RPL_WELCOME, ..)
        | Command::Response(Response::RPL_YOURHOST, ..)
        | Command::Response(Response::RPL_CREATED, ..)
        | Command::Response(Response::RPL_MYINFO, ..)
        | Command::Response(Response::RPL_ISUPPORT, ..)
        | Command::Response(Response::RPL_LUSERCLIENT, ..)
        | Command::Response(Response::RPL_LUSEROP, ..)
        | Command::Response(Response::RPL_LUSERUNKNOWN, ..)
        | Command::Response(Response::RPL_LUSERCHANNELS, ..)
        | Command::Response(Response::RPL_LUSERME, ..)
        | Command::Response(Response::RPL_MOTDSTART, ..)
        | Command::Response(Response::RPL_MOTD, ..)
        | Command::Response(Response::RPL_ENDOFMOTD, ..)
        | Command::Response(Response::ERR_NOTREGISTERED, ..)
        | Command::Response(Response::RPL_ENDOFNAMES, ..)
        | Command::Response(Response::RPL_ENDOFWHO, ..)
        | Command::PART(..)
        | Command::ChannelMODE(..)
        | Command::PING(..)
        | Command::PONG(..)
        | Command::QUIT(..)
        | Command::Response(Response::RPL_TOPICWHOTIME, ..) => trace!(log, "{:?}", msg),
        Command::Response(Response::RPL_NAMREPLY, ref args, ..) => {
            trace!(log, "Received NAMES list: {:?}", msg);
            chantracker::handle_names(cfg, srv, log, args)?;
        }
        Command::Response(Response::RPL_WHOREPLY, ref args) => {
            // RPL_WHOREPLY (352): Standard WHO response (fallback when WHOX not supported)
            trace!(log, "Received WHO response: {:?}", msg);
            // The realname/suffix is in the last arg (trailing parameter with spaces)
            let suffix = args.last().map(|s| s.as_str());
            chantracker::handle_who(cfg, srv, log, args, suffix)?;
        }
        Command::JOIN(ref channel, ..) => {
            trace!(log, "{:?}", msg);
            if let Some(nick) = msg.source_nickname() {
                if module_enabled_channel(cfg, channel, "chantracker") {
                    chantracker::handle_join(cfg, srv, log, msg)?;
                }
                if module_enabled_channel(cfg, channel, "quote") {
                    quote::handle_join(cfg, srv, log, channel, nick)?;
                }
            }
        }
        Command::Raw(ref cmd, ref args, ..) if cmd == "354" => {
            // RPL_WHOXREPLY (354): Extended WHO response with account info
            trace!(log, "Received WHOX response: {:?}", msg);
            chantracker::handle_whox(cfg, srv, log, args)?;
        }
        Command::Raw(ref cmd, ref args, ..) if cmd == "352" => {
            // RPL_WHOREPLY (352): ":server 352 <client> <channel> <user> <host> <server> <nick> <flags> :<hopcount> <realname>"
            trace!(log, "Received WHO response: {:?}", msg);
            // The realname is typically in the last arg (the trailing parameter)
            let suffix = args.last().map(|s| s.as_str());
            chantracker::handle_who(cfg, srv, log, args, suffix)?;
        }
        Command::Raw(ref cmd, ref args, ..) if cmd == "330" => {
            // RPL_WHOISACCOUNT (330): ":server 330 our_nick target_nick account :is logged in as"
            trace!(log, "Received WHOIS account response: {:?}", msg);
            chantracker::handle_whois_account(cfg, srv, log, args)?;
        }
        Command::Raw(ref cmd, ..) if cmd == "ACCOUNT" => {
            // ACCOUNT notification (IRCv3 account-notify capability)
            trace!(log, "Received ACCOUNT notification: {:?}", msg);
            chantracker::handle_account(cfg, srv, log, msg)?;
        }
        Command::Response(Response::RPL_TOPIC, ref content, ..) => {
            trace!(log, "Received RPL_TOPIC for {}: {}", content[1], content[2]);
            let channel = &content[1];
            let new_topic = &content[2];
            let server_key = cfg.address.clone();

            TOPICS
                .write()
                .entry(server_key.clone())
                .or_insert_with(HashMap::new)
                .insert(channel.clone(), new_topic.clone());

            if let Some((changed_by, _)) = RECENT_TOPIC_CHANGE
                .read()
                .get(&(server_key.clone(), channel.clone()))
            {
                if is_topic_initialized(&server_key, channel) {
                    send_topic_log_notification(cfg, srv, channel, changed_by, new_topic);
                }
            }

            mark_topic_initialized(&server_key, channel);
            RECENT_TOPIC_CHANGE
                .write()
                .remove(&(server_key, channel.clone()));
        }
        Command::TOPIC(ref channel, ref topic) => {
            trace!(log, "Received TOPIC for {}: {:?}", channel, topic);
            if let Some(topic) = topic {
                TOPICS
                    .write()
                    .entry(cfg.address.clone())
                    .or_insert_with(HashMap::new)
                    .insert(channel.clone(), topic.clone());
            }

            let changed_by = msg.source_nickname().unwrap_or("unknown");

            RECENT_TOPIC_CHANGE.write().insert(
                (cfg.address.clone(), channel.clone()),
                (changed_by.to_string(), true),
            );
        }
        Command::Raw(ref s, ..) if s == "250" || s == "265" || s == "266" => {
            trace!(log, "{:?}", msg)
        }
        Command::Response(Response::ERR_NOCHANMODES, ref content, ..) => {
            // Happens if the bot tries to join a protected channel before registration
            debug!(
                log,
                "Probably joined protected channel {:?} before registration, rejoining", content[1]
            );
            if let Some(key) = cfg
                .channels
                .iter()
                .find(|c| c.name == content[1])
                .and_then(|c| c.password.as_ref())
            {
                srv.send_join_with_keys::<&str, &str>(&content[1], key)?
            }
        }
        Command::Raw(ref s, ..) if s == "MODE" => {
            trace!(log, "Received MODE, hostname: {:?}", msg.prefix);

            if let Some(prefix) = &msg.prefix {
                HOSTNAMES
                    .write()
                    .entry(cfg.address.clone())
                    .or_insert_with(|| prefix.to_string());
            }
        }
        Command::PRIVMSG(ref target, ref content) => {
            debug!(
                log,
                "PRIVMSG from {} to {}: {}",
                msg.source_nickname().unwrap(),
                target,
                content
            );

            tell::handle_message(cfg, srv, log, msg)?;
            seen::handle_message(cfg, srv, log, msg)?;

            // Ignore msgs by other bots with the same nick
            // (e.g. when working under the hivemind wormy)
            if module_enabled_channel(cfg, &*target, "wormy")
                && msg.source_nickname().unwrap() == cfg.wormy_nick.as_ref().unwrap()
            {
                LAST_MESSAGE.store(false, Ordering::Release);
                return Ok(());
            }

            let reply_target = msg.response_target().unwrap();
            let private = !(target == reply_target);

            if content.is_empty() {
                return Ok(());
            }

            // For private messages, normalize content by adding command prefix if missing
            let normalized_content: std::borrow::Cow<str> = if private {
                let first_char = content.chars().nth(0).unwrap();
                if first_char != command_modifier && first_char != command_modifier2 {
                    // Add default command prefix for private messages
                    format!("{}{}", command_modifier, content).into()
                } else {
                    content.into()
                }
            } else {
                content.into()
            };
            let content = normalized_content.as_ref();

            // Check if msg is a command, handle command/context modules
            if content.chars().nth(0).unwrap() == command_modifier2 {
                if (private || module_enabled_channel(cfg, &*target, "duckduckgo"))
                    && content[1..].starts_with("ddg")
                {
                    trace!(log, "Starting ?ddg");
                    let reply = ddg::handle(
                        cfg,
                        content[4..].trim(),
                        &*target,
                        msg.source_nickname().unwrap_or("Unknown"),
                    )?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "duckduckgo"))
                    && content[1..].starts_with('g')
                {
                    trace!(log, "Starting ?g");
                    let reply = ddg::handle(
                        cfg,
                        content[2..].trim(),
                        &*target,
                        msg.source_nickname().unwrap_or("Unknown"),
                    )?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                }
            }
            if content.chars().nth(0).unwrap() == command_modifier {
                if content[1..].starts_with("help") {
                    trace!(log, "Replying to .help");
                    let nick = msg.source_nickname().unwrap();
                    if let Some(reply) = help::handle(cfg, &*target, content, private, nick) {
                        send_segmented_message(
                            cfg,
                            srv,
                            log,
                            msg.source_nickname().unwrap(),
                            &reply,
                        )?;
                    }
                } else if content[1..].starts_with("list") {
                    trace!(log, "Replying to .list");
                    let nick = msg.source_nickname().unwrap();
                    let reply = help::list_commands(cfg, &*target, private, nick);
                    send_segmented_message(cfg, srv, log, msg.source_nickname().unwrap(), &reply)?;
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("admin")
                {
                    trace!(log, "Starting .admin");
                    let args = if content.len() > 6 && &content[6..7] == " " {
                        &content[7..]
                    } else {
                        ""
                    };
                    let reply = chantracker::handle_admin_command(cfg, srv, log, msg, args)?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && (content[1..].starts_with("b ") || content[1..].starts_with("b#"))
                {
                    let reply = chantracker::handle_ban_command(
                        cfg,
                        srv,
                        log,
                        msg,
                        &content[2..],
                        "b",
                        false,
                    )?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && (content[1..].starts_with("ub ") || content[1..].starts_with("ub#"))
                {
                    let reply = chantracker::handle_ban_command(
                        cfg,
                        srv,
                        log,
                        msg,
                        &content[2..],
                        "b",
                        true,
                    )?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && (content[1..].starts_with("q ") || content[1..].starts_with("q#"))
                {
                    let reply = chantracker::handle_ban_command(
                        cfg,
                        srv,
                        log,
                        msg,
                        &content[2..],
                        "q",
                        false,
                    )?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && (content[1..].starts_with("uq ") || content[1..].starts_with("uq#"))
                {
                    trace!(log, "Handling .uq command with args: {}", &content[3..]);
                    let reply = chantracker::handle_ban_command(
                        cfg,
                        srv,
                        log,
                        msg,
                        &content[3..],
                        "q",
                        true,
                    )?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && (content[1..].starts_with("i ") || content[1..].starts_with("i#"))
                {
                    let reply = chantracker::handle_ban_command(
                        cfg,
                        srv,
                        log,
                        msg,
                        &content[2..],
                        "I",
                        false,
                    )?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && (content[1..].starts_with("ui ") || content[1..].starts_with("ui#"))
                {
                    let reply = chantracker::handle_ban_command(
                        cfg,
                        srv,
                        log,
                        msg,
                        &content[2..],
                        "I",
                        true,
                    )?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && (content[1..].starts_with("e ") || content[1..].starts_with("e#"))
                {
                    let reply = chantracker::handle_ban_command(
                        cfg,
                        srv,
                        log,
                        msg,
                        &content[2..],
                        "e",
                        false,
                    )?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && (content[1..].starts_with("ue ") || content[1..].starts_with("ue#"))
                {
                    let reply = chantracker::handle_ban_command(
                        cfg,
                        srv,
                        log,
                        msg,
                        &content[2..],
                        "e",
                        true,
                    )?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("info ")
                {
                    if let Ok(ban_id) = content[6..].trim().parse::<i32>() {
                        let reply = chantracker::handle_info_command(cfg, srv, msg, ban_id)?;
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("detail ")
                {
                    if let Ok(ban_id) = content[8..].trim().parse::<i32>() {
                        let reply = chantracker::handle_detail_command(cfg, srv, msg, ban_id)?;
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("affect ")
                {
                    if let Ok(ban_id) = content[8..].trim().parse::<i32>() {
                        let reply = chantracker::handle_affect_command(cfg, srv, msg, ban_id)?;
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("query ")
                {
                    let parts: Vec<&str> = content[7..].split_whitespace().collect();
                    let reply = if parts.is_empty() {
                        if private {
                            "Usage: .query #channel <pattern> (channel required in private message)".to_string()
                        } else {
                            "Usage: .query <pattern>".to_string()
                        }
                    } else {
                        let (channel, pattern) = if parts[0].starts_with('#') {
                            if parts.len() < 2 {
                                (None, None)
                            } else {
                                (Some(parts[0]), Some(parts[1..].join(" ")))
                            }
                        } else {
                            if private {
                                (None, None)
                            } else {
                                (Some(target.as_str()), Some(parts.join(" ")))
                            }
                        };

                        match (channel, pattern) {
                            (Some(ch), Some(pat)) => {
                                chantracker::handle_query_command(cfg, srv, msg, &pat, Some(ch), false)?
                            }
                            _ => {
                                if private {
                                    "Usage: .query #channel <pattern> (channel required in private message)".to_string()
                                } else {
                                    "Usage: .query #channel <pattern>".to_string()
                                }
                            }
                        }
                    };
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("pending")
                {
                    let args_str = if content.len() > 9 { content[9..].trim() } else { "" };
                    let parts: Vec<&str> = args_str.split_whitespace().collect();

                    let channel = if !parts.is_empty() && parts[0].starts_with('#') {
                        Some(parts[0])
                    } else if !private {
                        Some(target.as_str())
                    } else {
                        None
                    };

                    let reply = if channel.is_none() && private {
                        "Usage: .pending #channel (channel required in private message)".to_string()
                    } else {
                        chantracker::handle_pending_command(cfg, srv, msg, channel, None, None, false)?
                    };
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("check ")
                {
                    let parts: Vec<&str> = content[7..].split_whitespace().collect();
                    let reply = if parts.is_empty() {
                        if private {
                            "Usage: .check #channel <nick|hostmask> (channel required in private message)".to_string()
                        } else {
                            "Usage: .check <nick|hostmask>".to_string()
                        }
                    } else {
                        let (channel, nick_or_mask) = if parts[0].starts_with('#') {
                            if parts.len() < 2 {
                                (None, None)
                            } else {
                                (Some(parts[0]), Some(parts[1]))
                            }
                        } else if !private {
                            (Some(target.as_str()), Some(parts[0]))
                        } else {
                            (None, None)
                        };

                        match (channel, nick_or_mask) {
                            (Some(ch), Some(nick)) => {
                                chantracker::handle_check_command(cfg, srv, msg, ch, nick)?
                            }
                            _ => {
                                if private {
                                    "Usage: .check #channel <nick|hostmask> (channel required in private message)".to_string()
                                } else {
                                    "Usage: .check #channel <nick|hostmask>".to_string()
                                }
                            }
                        }
                    };
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("edit ")
                {
                    let parts: Vec<&str> = content[6..].split_whitespace().collect();
                    if parts.len() >= 2 {
                        let reply = chantracker::handle_edit_command(
                            cfg,
                            srv,
                            msg,
                            parts[0],
                            Some(parts[1]),
                        )?;
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("mark ")
                {
                    let parts: Vec<&str> = content[6..].splitn(2, ' ').collect();
                    if parts.len() >= 2 {
                        let reply =
                            chantracker::handle_mark_command(cfg, srv, msg, parts[0], parts[1])?;
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("summary")
                {
                    let args_str = if content.len() > 9 { content[9..].trim() } else { "" };
                    let parts: Vec<&str> = args_str.split_whitespace().collect();

                    let channel = if !parts.is_empty() && parts[0].starts_with('#') {
                        Some(parts[0])
                    } else if !private {
                        Some(target.as_str())
                    } else {
                        None
                    };

                    let reply = if let Some(ch) = channel {
                        chantracker::handle_summary_command(cfg, srv, msg, ch)?
                    } else {
                        "Usage: .summary #channel (channel required in private message)".to_string()
                    };
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("k ")
                {
                    let reply =
                        chantracker::handle_kick_command(cfg, srv, log, msg, &content[2..])?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && (&content[1..] == "op" || content[1..].starts_with("op "))
                {
                    let args = if &content[1..] == "op" {
                        ""
                    } else {
                        &content[3..]
                    };
                    let reply = chantracker::handle_op_command(cfg, srv, log, msg, args)?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && (&content[1..] == "deop" || content[1..].starts_with("deop "))
                {
                    let args = if &content[1..] == "deop" {
                        ""
                    } else {
                        &content[5..]
                    };
                    let reply = chantracker::handle_deop_command(cfg, srv, log, msg, args)?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "chantracker"))
                    && content[1..].starts_with("mode ")
                {
                    let reply =
                        chantracker::handle_mode_command(cfg, srv, log, msg, &content[5..])?;
                    if !reply.is_empty() {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "imdb"))
                    && content[1..].starts_with("imdb ")
                {
                    trace!(log, "Starting .imdb");
                    let reply = imdb::handle_command(
                        cfg,
                        content[6..].trim(),
                        msg.source_nickname().unwrap_or("Unknown"),
                    )?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "mal"))
                    && content[1..].starts_with("anime ")
                {
                    trace!(log, "Starting .anime");
                    let reply = mal::handle_anime_command(
                        cfg,
                        content[7..].trim(),
                        msg.source_nickname().unwrap_or("Unknown"),
                    )?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "mal"))
                    && content[1..].starts_with("manga ")
                {
                    trace!(log, "Starting .manga");
                    let reply = mal::handle_manga_command(
                        cfg,
                        content[7..].trim(),
                        msg.source_nickname().unwrap_or("Unknown"),
                    )?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if content[1..].starts_with("ping") {
                    trace!(log, "Replying to .ping");
                    if let Some(reply) = ping::handle(content) {
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "quote"))
                    && content[1..].starts_with("addquote ")
                {
                    trace!(log, "Starting .addquote");
                    let reply = quote::handle_addquote(cfg, srv, log, msg, content[10..].trim())?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                } else if (private || module_enabled_channel(cfg, &*target, "quote"))
                    && content[1..].starts_with("delquote ")
                {
                    trace!(log, "Starting .delquote");
                    let reply = quote::handle_delquote(cfg, srv, log, msg, content[10..].trim())?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                } else if (private || module_enabled_channel(cfg, &*target, "quote"))
                    && (&content[1..] == "quote" || content[1..].starts_with("quote "))
                {
                    trace!(log, "Starting .quote");
                    let args = if &content[1..] == "quote" {
                        ""
                    } else {
                        content[7..].trim()
                    };
                    let reply = quote::handle_quote(cfg, srv, log, msg, args)?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                } else if (private || module_enabled_channel(cfg, &*target, "quote"))
                    && &content[1..] == "anyquote"
                {
                    trace!(log, "Starting .anyquote");
                    let reply = quote::handle_anyquote(cfg, srv, log, msg, "")?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                } else if (private || module_enabled_channel(cfg, &*target, "currency"))
                    && (&content[1..] == "c" || content[1..].starts_with("c "))
                {
                    trace!(log, "Starting .c");
                    let reply = currency::handle(
                        cfg,
                        content[2..].trim(),
                        msg.source_nickname().unwrap_or("Unknown"),
                    )?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if &content[1..] == "exit" || &content[1..] == "quit" {
                    if cfg
                        .owners
                        .iter()
                        .any(|o| o == msg.source_nickname().unwrap())
                    {
                        info!(log, "Exit requested!");
                        process::exit(2);
                    }
                } else if &content[1..] == "who" && module_enabled_channel(cfg, &*target, "wormy") {
                    if LAST_MESSAGE.load(Ordering::Acquire) {
                        send_segmented_message(
                            cfg,
                            srv,
                            log,
                            reply_target,
                            "enju of the hive replied to the last command/url",
                        )?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "tell"))
                    && content[1..].starts_with("tell")
                {
                    trace!(log, "Starting .tell");
                    let reply = tell::add(cfg, log, msg, private)?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "aotw"))
                    && (&content[1..] == "aotw" || content[1..].starts_with("aotw "))
                {
                    trace!(log, "Starting .aotw");
                    aotw::handle_command(cfg, srv, log, msg, content)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "motw"))
                    && (&content[1..] == "motw" || content[1..].starts_with("motw "))
                {
                    trace!(log, "Starting .motw");
                    motw::handle_command(cfg, srv, log, msg, content)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "hotw"))
                    && (&content[1..] == "hotw" || content[1..].starts_with("hotw "))
                {
                    trace!(log, "Starting .hotw");
                    hotw::handle_command(cfg, srv, log, msg, content)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "aotw"))
                    && content[1..].starts_with("rotate aotw")
                {
                    if cfg
                        .owners
                        .iter()
                        .any(|o| o == msg.source_nickname().unwrap())
                    {
                        trace!(log, "Starting .rotate aotw");
                        aotw::manual_rotate(cfg, srv, &*target)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "motw"))
                    && content[1..].starts_with("rotate motw")
                {
                    if cfg
                        .owners
                        .iter()
                        .any(|o| o == msg.source_nickname().unwrap())
                    {
                        trace!(log, "Starting .rotate motw");
                        motw::manual_rotate(cfg, srv, &*target)?;
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "hotw"))
                    && content[1..].starts_with("rotate hotw")
                {
                    if cfg
                        .owners
                        .iter()
                        .any(|o| o == msg.source_nickname().unwrap())
                    {
                        trace!(log, "Starting .rotate hotw");
                        hotw::manual_rotate(cfg, srv, &*target)?;
                    }
                } else if content[1..].starts_with("join ") {
                    if cfg
                        .owners
                        .iter()
                        .any(|o| o == msg.source_nickname().unwrap())
                    {
                        let parts: Vec<&str> = content[6..].split_whitespace().collect();
                        if let Some(channel) = parts.get(0) {
                            if let Some(key) = parts.get(1) {
                                srv.send_join_with_keys::<&str, &str>(channel, key)?;
                            } else {
                                srv.send_join(channel)?;
                            }
                        }
                    }
                } else if &content[1..] == "part" || content[1..].starts_with("part ") {
                    if cfg
                        .owners
                        .iter()
                        .any(|o| o == msg.source_nickname().unwrap())
                    {
                        let parts: Vec<&str> = if content[1..].len() > 4 {
                            content[6..].split_whitespace().collect()
                        } else {
                            Vec::new()
                        };

                        if let Some(first) = parts.get(0) {
                            if first.starts_with('#') {
                                let reason = parts[1..].join(" ");
                                srv.send(Command::PART(first.to_string(), Some(reason)))?;
                            } else {
                                let reason = parts.join(" ");
                                srv.send(Command::PART(reply_target.to_string(), Some(reason)))?;
                            }
                        } else if reply_target.starts_with('#') {
                            srv.send_part(reply_target)?;
                        }
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "duckduckgo"))
                    && content[1..].starts_with("ddg")
                {
                    trace!(log, "Starting .ddg");
                    let reply = ddg::handle(
                        cfg,
                        content[4..].trim(),
                        &*target,
                        msg.source_nickname().unwrap_or("Unknown"),
                    )?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "duckduckgo"))
                    && content[1..].starts_with('g')
                {
                    trace!(log, "Starting .g");
                    let reply = ddg::handle(
                        cfg,
                        content[2..].trim(),
                        &*target,
                        msg.source_nickname().unwrap_or("Unknown"),
                    )?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "wolframalpha"))
                    && content[1..].starts_with("wa")
                {
                    trace!(log, "Starting .ddg !wa");
                    let reply = url::handle(
                        cfg,
                        Url::parse(
                            &("https://www.wolframalpha.com/input/?i=".to_owned()
                                + content[3..].trim()),
                        )?,
                        &*target,
                        false,
                        content,
                    )?;
                    let prefix = if content.to_lowercase().contains("nsfw") {
                        "\x0304^ NSFW\x03 | "
                    } else {
                        ""
                    };
                    let reply = format!("{}{}", prefix, reply);
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "jisho"))
                    && content[1..].starts_with("jisho")
                {
                    trace!(log, "Starting .ddg !jisho");
                    let reply = url::handle(
                        cfg,
                        Url::parse(&("http://jisho.org/search/".to_owned() + content[6..].trim()))?,
                        &*target,
                        false,
                        content,
                    )?;
                    let prefix = if content.to_lowercase().contains("nsfw") {
                        "\x0304^ NSFW\x03 | "
                    } else {
                        ""
                    };
                    let reply = format!("{}{}", prefix, reply);
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "weather"))
                    && content[1..].starts_with("weather")
                {
                    trace!(log, "Starting .weather");
                    let nick = msg.source_nickname().unwrap();
                    let reply = weather::handle(cfg, srv, log, &content[8..], nick)?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "np"))
                    && content[1..].starts_with("np")
                {
                    trace!(log, "Starting .np");
                    let nick = msg.source_nickname().unwrap();
                    let reply = np::handle(cfg, srv, log, &content[3..].trim(), nick)?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "time"))
                    && content[1..].starts_with("time")
                {
                    trace!(log, "Starting .time");
                    let nick = msg.source_nickname().unwrap();
                    let reply = time::handle(cfg, srv, log, &content[5..], nick)?;
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "choose"))
                    && content[1..].starts_with("choose")
                {
                    trace!(log, "Starting .choose");
                    let opts = shlex::split(&content[8..]).unwrap();
                    let reply = opts.choose(&mut thread_rng()).unwrap();
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "eightball"))
                    && content[1..].starts_with("8ball")
                {
                    trace!(log, "Starting .8ball");
                    let nick = msg.source_nickname().unwrap();
                    let reply = eightball::handle(nick);
                    send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                } else if (private || module_enabled_channel(cfg, &*target, "openrouter"))
                    && content[1..].starts_with("askai")
                {
                    trace!(log, "Starting .askai");
                    let nick = msg.source_nickname().unwrap_or("Unknown");
                    let question = content[6..].trim();
                    if question.is_empty() {
                        let reply = "\x02[askai]\x02 Usage: .askai <question>".to_string();
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                    } else {
                        let reply = openrouter::handle(cfg, question, nick)?;
                        send_segmented_message(cfg, srv, log, reply_target, &reply)?;
                        if module_enabled_channel(cfg, &*target, "wormy") {
                            LAST_MESSAGE.store(true, Ordering::Release);
                        }
                    }
                } else {
                    debug!(log, "Unknown command {}", &content[1..]);
                }
            } else if private || module_enabled_channel(cfg, &*target, "url-info") {
                lazy_static! {
                    static ref URL_REGEX: Regex = Regex::new(
                        "\
                        .*?\
                        (?:\
                            (?:<){0,}(?P<url>\
                                (?:(?:http)|(?:https))://\
                                (?:[^\\s>]*?\\.){1,}\
                                [^\\s>]*\
                            )(?:>){0,})\
                        .*?"
                    )
                    .unwrap();
                };
                let replies = URL_REGEX
                    .captures_iter(content)
                    .collect::<Vec<_>>()
                    .par_iter()
                    .map(|cap| {
                        let url = Url::parse(cap.name("url").unwrap().as_str()).unwrap();
                        trace!(log, "URL match: {:?}", url);
                        if private
                            || !cfg.channels.iter().any(|c| {
                                let domain = url.domain().unwrap();
                                *c.name == *target
                                    && c.url_blacklisted_domains
                                        .iter()
                                        .any(|ds| ds.iter().any(|d| *d == *domain))
                            })
                        {
                            Some(url::handle(cfg, url, &*target, true, content))
                        } else {
                            None
                        }
                    })
                    .filter_map(|e| e)
                    .collect::<Vec<Result<String>>>();

                let mut combined_reply = String::new();
                let prefix = if content.to_lowercase().contains("nsfw") {
                    "\x0304^ NSFW\x03 | "
                } else {
                    ""
                };
                combined_reply.push_str(prefix);

                let mut first = true;
                for reply in replies.into_iter() {
                    match reply {
                        Ok(reply) => {
                            if !first {
                                combined_reply.push_str(" | ");
                            }
                            combined_reply.push_str(&reply);
                            first = false;
                        }
                        Err(e) => {
                            crit!(log, "{:?}", e);
                        }
                    }
                }

                if !first {
                    let reply_target = msg.response_target().unwrap();
                    send_segmented_message(cfg, srv, log, reply_target, &combined_reply).unwrap();
                    if module_enabled_channel(cfg, &*target, "wormy") {
                        LAST_MESSAGE.store(true, Ordering::Release);
                    }
                }
            }
        }
        _ => {
            warn!(log, "Unhandled message: {:?}", msg);
        }
    }
    Ok(())
}

fn module_enabled_channel(cfg: &ServerCfg, target: &str, module: &str) -> bool {
    cfg.channels
        .iter()
        .any(|c| c.name == target && c.modules.iter().any(|m| m == module))
}

pub fn with_database<T, F>(cfg: &ServerCfg, fun: F) -> Result<T>
where
    F: Fn(&mut SqliteConnection) -> Result<T>,
{
    lazy_static! {
        static ref DATABASE_CONNS: RwLock<HashMap<String, Mutex<SqliteConnection>>> =
            RwLock::new(HashMap::new());
    };

    let establish_conn = || -> Result<Mutex<SqliteConnection>> {
        let mut conn = SqliteConnection::establish(&cfg.database).map_err(Error::from)?;
        conn.run_pending_migrations(MIGRATIONS)
            .map_err(|e| Error::String(e.to_string()))?;
        Ok(Mutex::new(conn))
    };

    let mut guard = (*DATABASE_CONNS).write();
    if !guard.contains_key(&cfg.address) {
        guard.insert(cfg.address.clone(), establish_conn()?);
    }
    let guard = RwLockWriteGuard::downgrade(guard);
    let res = fun(&mut *guard.get(&cfg.address).unwrap().lock());
    match res {
        Err(_) => {
            drop(guard);
            let mut guard = (*DATABASE_CONNS).write();
            guard.remove(&cfg.address);
            guard.insert(cfg.address.clone(), establish_conn()?);
            let guard = RwLockWriteGuard::downgrade(guard);
            // FIXME: Why is the local var required?…
            let r = fun(&mut *guard.get(&cfg.address).unwrap().lock());
            r
        }
        res => res,
    }
}

fn send_segmented_message(
    cfg: &ServerCfg,
    srv: &Sender,
    log: &Logger,
    target: &str,
    msg: &str,
) -> Result<()> {
    let msg_bytes = msg.bytes().len();
    // :<hostname> PRIVMSG <target> :\u{200B}<message>
    let hostname_len = HOSTNAMES
        .read()
        .get(&cfg.address)
        .map(|h| h.len())
        .unwrap_or_else(|| cfg.address.len());
    let fix_bytes = 1 + hostname_len + 9 + target.bytes().len() + 3;
    trace!(log, "Msg bytes: {}; Fix bytes: {}", msg_bytes, fix_bytes);

    let send = |msg: &str| srv.send_privmsg(target, &msg.replace('\n', " "));

    if msg_bytes + fix_bytes <= MESSAGE_BYTES_LIMIT {
        trace!(log, "Message does not exceed limit: {}", msg);
        send(&("\u{200B}".to_owned() + msg))?;
    } else {
        let mut count = 0;
        let mut unescaped_controls = [false, false, false, false, false, false, false];
        let mut color_code = String::with_capacity(5);
        let mut current_msg = String::with_capacity(MESSAGE_BYTES_LIMIT - fix_bytes);
        current_msg.push_str("\u{200B}");
        let mut graphemes = UnicodeSegmentation::graphemes(msg, true).peekable();
        // We don't use a for loop because we need to mutably access graphemes below
        loop {
            if let Some(next) = graphemes.next() {
                // For magic values see https://stackoverflow.com/questions/1391610/embed-
                //mirc-color-codes-into-a-c-sharp-literal/13382032#13382032
                if next == "\x02" {
                    if unescaped_controls[0] {
                        count -= 1;
                        unescaped_controls[0] = false;
                    } else {
                        count += 1;
                        unescaped_controls[0] = true;
                    }
                } else if next == "\x03" {
                    if unescaped_controls[1] {
                        count -= 1 + color_code.len();
                        color_code.clear();
                        unescaped_controls[1] = false;
                    } else {
                        // worst case: \x0315,15
                        let first = graphemes.next().unwrap();
                        if *graphemes.peek().unwrap() == "," {
                            // \x031,1
                            let _ = graphemes.next().unwrap();
                            let second = graphemes.next().unwrap();
                            if graphemes.peek().unwrap().parse::<usize>().is_ok() {
                                // \x031,15
                                let third = graphemes.next().unwrap();
                                count += 6;
                                color_code.push_str(first);
                                color_code.push_str(",");
                                color_code.push_str(second);
                                color_code.push_str(third);
                            } else {
                                // \x031,1
                                count += 5;
                                color_code.push_str(first);
                                color_code.push_str(",");
                                color_code.push_str(second);
                            }
                        } else if graphemes.peek().unwrap().parse::<usize>().is_ok() {
                            // \x0315
                            let second = graphemes.next().unwrap();
                            if *graphemes.peek().unwrap() == "," {
                                // \x0315,1
                                let _ = graphemes.next().unwrap();
                                let third = graphemes.next().unwrap();
                                if graphemes.peek().unwrap().parse::<usize>().is_ok() {
                                    // \x0315,15
                                    count += 7;
                                    let fourth = graphemes.next().unwrap();
                                    color_code.push_str(first);
                                    color_code.push_str(second);
                                    color_code.push_str(",");
                                    color_code.push_str(third);
                                    color_code.push_str(fourth);
                                } else {
                                    // \x0315,1
                                    count += 6;
                                    color_code.push_str(first);
                                    color_code.push_str(second);
                                    color_code.push_str(",");
                                    color_code.push_str(third);
                                }
                            } else {
                                // \x0315
                                let second = graphemes.next().unwrap();
                                count += 4;
                                color_code.push_str(first);
                                color_code.push_str(second);
                            }
                        } else {
                            // \x031
                            count += 3;
                            color_code.push_str(first);
                        }
                        unescaped_controls[1] = true;
                    }
                } else if next == "\x09" {
                    if unescaped_controls[2] {
                        count -= 1;
                        unescaped_controls[2] = false;
                    } else {
                        count += 1;
                        unescaped_controls[2] = true;
                    }
                } else if next == "\x13" {
                    if unescaped_controls[3] {
                        count -= 1;
                        unescaped_controls[3] = false;
                    } else {
                        count += 1;
                        unescaped_controls[3] = true;
                    }
                } else if next == "\x15" {
                    if unescaped_controls[4] {
                        count -= 1;
                        unescaped_controls[4] = false;
                    } else {
                        count += 1;
                        unescaped_controls[4] = true;
                    }
                } else if next == "\x1f" {
                    if unescaped_controls[5] {
                        count -= 1;
                        unescaped_controls[5] = false;
                    } else {
                        count += 1;
                        unescaped_controls[5] = true;
                    }
                } else if next == "\x16" {
                    if unescaped_controls[6] {
                        count -= 1;
                        unescaped_controls[6] = false;
                    } else {
                        count += 1;
                        unescaped_controls[6] = true;
                    }
                }

                let len = next.bytes().len();
                if count + len > MESSAGE_BYTES_LIMIT - fix_bytes {
                    let if_any_unescaped_push = |out: &mut String, new_line| {
                        if unescaped_controls[0] {
                            out.push_str("\x02");
                        }
                        if unescaped_controls[1] {
                            out.push_str("\x03");
                            if new_line {
                                out.push_str(&color_code);
                            }
                        }
                        if unescaped_controls[2] {
                            out.push_str("\x09");
                        }
                        if unescaped_controls[3] {
                            out.push_str("\x13");
                        }
                        if unescaped_controls[4] {
                            out.push_str("\x15");
                        }
                        if unescaped_controls[5] {
                            out.push_str("\x1f");
                        }
                        if unescaped_controls[6] {
                            out.push_str("\x16");
                        }
                    };

                    if_any_unescaped_push(&mut current_msg, false);
                    trace!(log, "Sending {} cut msg: {:?}", target, &current_msg);

                    send(&current_msg)?;
                    count = 0;
                    current_msg.clear();
                    current_msg.push_str("\u{200B}");
                    if_any_unescaped_push(&mut current_msg, true);
                }
                count += len;
                current_msg.push_str(next);
            } else {
                if !current_msg.is_empty() {
                    send(&current_msg)?;
                }
                break;
            }
        }
    }
    Ok(())
}

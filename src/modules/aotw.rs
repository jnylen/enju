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

use chrono::{Datelike, Duration, TimeZone, Utc};
use diesel;
use diesel::prelude::*;
use irc::client::prelude::*;
use irc::client::Sender;
use regex::Regex;
use slog::Logger;
use std::sync::Arc;

use crate::config::ServerCfg;
use crate::errors::*;
use crate::models;
use crate::schema;
use schema::aotw_entries::dsl as entries_dsl;
use schema::aotw_state::dsl as state_dsl;

pub fn handle_command(
    cfg: &ServerCfg,
    srv: &Sender,
    _log: &Logger,
    msg: &Message,
    content: &str,
) -> Result<()> {
    let source_nick = match msg.source_nickname() {
        Some(nick) => nick,
        None => return Ok(()),
    };

    let target = match msg.response_target() {
        Some(t) => t,
        None => return Ok(()),
    };

    let private = target == source_nick;
    if private {
        srv.send_privmsg(target, "The .aotw command can only be used in channels.")?;
        return Ok(());
    }

    if !super::module_enabled_channel(cfg, target, "aotw") {
        return Ok(());
    }

    let args = content[".aotw".len()..].trim();

    if args.is_empty() {
        // Show current AOTW
        show_aotw(cfg, srv, target)?;
    } else {
        // Set user's AOTW
        set_aotw(cfg, srv, target, source_nick, args)?;
    }

    Ok(())
}

fn set_aotw(cfg: &ServerCfg, srv: &Sender, channel: &str, nick: &str, text: &str) -> Result<()> {
    let new_entry = models::NewAotwEntry {
        server_addr: &cfg.address,
        channel,
        nick,
        text,
    };

    super::with_database(cfg, |db| {
        diesel::insert_into(entries_dsl::aotw_entries)
            .values(&new_entry)
            .on_conflict((
                entries_dsl::server_addr,
                entries_dsl::channel,
                entries_dsl::nick,
            ))
            .do_update()
            .set(entries_dsl::text.eq(text))
            .execute(db)?;
        Ok(())
    })?;

    srv.send_privmsg(channel, &format!("{}: You've set your pick to {}. It will be automatically selected for Anime of the Week when your next turn comes.", nick, text))?;
    Ok(())
}

fn show_aotw(cfg: &ServerCfg, srv: &Sender, channel: &str) -> Result<()> {
    let state = super::with_database(cfg, |db| {
        Ok(state_dsl::aotw_state
            .filter(state_dsl::server_addr.eq(&cfg.address))
            .filter(state_dsl::channel.eq(channel))
            .first::<models::AotwState>(db)
            .optional()?)
    })?;

    if let Some(state) = state {
        if let (Some(current_nick), Some(current_text)) = (state.current_nick, state.current_text) {
            srv.send_privmsg(
                channel,
                &format!(
                    "Current Anime of the Week (by {}): {}",
                    current_nick, current_text
                ),
            )?;
            return Ok(());
        }
    }

    srv.send_privmsg(
        channel,
        "No Anime of the Week has been set for this channel yet.",
    )?;
    Ok(())
}

pub fn manual_rotate(cfg: &ServerCfg, srv: &Sender, channel: &str) -> Result<()> {
    let state = super::with_database(cfg, |db| {
        Ok(state_dsl::aotw_state
            .filter(state_dsl::server_addr.eq(&cfg.address))
            .filter(state_dsl::channel.eq(channel))
            .first::<models::AotwState>(db)
            .optional()?)
    })?;

    rotate(cfg, srv, channel, &state)
}

pub fn spawn_task(cfg: Arc<ServerCfg>, srv: Sender, log: Logger) {
    tokio::spawn(async move {
        loop {
            for channel in &cfg.channels {
                if channel.modules.iter().any(|m| m == "aotw") {
                    if let Err(e) = rotate_if_needed(&cfg, &srv, &channel.name) {
                        error!(log, "Error rotating AOTW for {}: {:?}", channel.name, e);
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(600)).await;
        }
    });
}

fn rotate_if_needed(cfg: &ServerCfg, srv: &Sender, channel: &str) -> Result<()> {
    let now = Utc::now();

    // Calculate the most recent Monday at 00:00:00 UTC
    let days_since_monday = now.weekday().num_days_from_monday();
    let this_monday = Utc
        .with_ymd_and_hms(now.year(), now.month(), now.day(), 0, 0, 0)
        .unwrap()
        - Duration::days(days_since_monday as i64);

    let state = super::with_database(cfg, |db| {
        Ok(state_dsl::aotw_state
            .filter(state_dsl::server_addr.eq(&cfg.address))
            .filter(state_dsl::channel.eq(channel))
            .first::<models::AotwState>(db)
            .optional()?)
    })?;

    let needs_rotation = match state {
        Some(ref s) => {
            let last_rotation = chrono::DateTime::parse_from_rfc3339(&s.last_rotation)
                .map(|dt| dt.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc.timestamp_opt(0, 0).unwrap());
            last_rotation < this_monday
        }
        None => true,
    };

    if needs_rotation {
        rotate(cfg, srv, channel, &state)?;
    }

    Ok(())
}

fn rotate(
    cfg: &ServerCfg,
    srv: &Sender,
    channel: &str,
    state: &Option<models::AotwState>,
) -> Result<()> {
    let entries = super::with_database(cfg, |db| {
        Ok(entries_dsl::aotw_entries
            .filter(entries_dsl::server_addr.eq(&cfg.address))
            .filter(entries_dsl::channel.eq(channel))
            .order(entries_dsl::nick.asc())
            .load::<models::AotwEntry>(db)?)
    })?;

    if entries.is_empty() {
        return Ok(());
    }

    let next_entry = match state {
        Some(ref s) => {
            if let Some(ref current_nick) = s.current_nick {
                let current_index = entries.iter().position(|e| &e.nick == current_nick);
                match current_index {
                    Some(idx) => &entries[(idx + 1) % entries.len()],
                    None => &entries[0],
                }
            } else {
                &entries[0]
            }
        }
        None => &entries[0],
    };

    let now_str = Utc::now().to_rfc3339();
    let new_state = models::NewAotwState {
        server_addr: &cfg.address,
        channel,
        current_nick: Some(&next_entry.nick),
        current_text: Some(&next_entry.text),
        last_rotation: &now_str,
    };

    super::with_database(cfg, |db| {
        diesel::insert_into(state_dsl::aotw_state)
            .values(&new_state)
            .on_conflict((state_dsl::server_addr, state_dsl::channel))
            .do_update()
            .set((
                state_dsl::current_nick.eq(Some(&next_entry.nick)),
                state_dsl::current_text.eq(Some(&next_entry.text)),
                state_dsl::last_rotation.eq(&now_str),
            ))
            .execute(db)?;

        // Clear the user's entry after picking it
        diesel::delete(entries_dsl::aotw_entries)
            .filter(entries_dsl::server_addr.eq(&cfg.address))
            .filter(entries_dsl::channel.eq(channel))
            .filter(entries_dsl::nick.eq(&next_entry.nick))
            .execute(db)?;

        Ok(())
    })?;

    srv.send_privmsg(
        channel,
        &format!(
            "New Anime of the Week (by {}): {}",
            next_entry.nick, next_entry.text
        ),
    )?;

    update_topic(cfg, srv, channel, &next_entry.nick, &next_entry.text)?;

    Ok(())
}

fn update_topic(
    cfg: &ServerCfg,
    srv: &Sender,
    channel: &str,
    nick: &str,
    text: &str,
) -> Result<()> {
    if let Some(topic) = super::get_topic(cfg, channel) {
        let re = Regex::new(r"Anime of the Week: [^|]+ \(chosen by [^)]+\)").unwrap();
        let replacement = format!("Anime of the Week: {} (chosen by {})", text, nick);
        let new_topic = re.replace(&topic, replacement.as_str()).to_string();

        if new_topic != topic {
            srv.send_privmsg("ChanServ", &format!("TOPIC {} {}", channel, new_topic))?;
        }
    }
    Ok(())
}

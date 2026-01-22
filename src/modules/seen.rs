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

use chrono::Utc;
use chrono_humanize::{Accuracy, HumanTime, Tense};
use diesel;
use diesel::prelude::*;
use irc::client::prelude::*;
use irc::client::Sender;
use slog::Logger;

use crate::config::ServerCfg;
use crate::errors::*;
use crate::models;
use crate::schema;
use schema::seen_users::dsl;

diesel::define_sql_function!(fn lower(x: diesel::sql_types::Text) -> diesel::sql_types::Text);

pub fn handle_message(cfg: &ServerCfg, srv: &Sender, _log: &Logger, msg: &Message) -> Result<()> {
    let source_nick = match msg.source_nickname() {
        Some(nick) => nick,
        None => return Ok(()),
    };

    let target = match msg.response_target() {
        Some(t) => t,
        None => return Ok(()),
    };

    if let Command::PRIVMSG(_, ref content) = msg.command {
        let private = target == source_nick;

        // Update seen entry
        let now = Utc::now().to_rfc3339();
        let new_seen = models::NewSeenUser {
            server_addr: &cfg.address,
            channel: target,
            nick: source_nick,
            message: content,
            time: &now,
        };

        super::with_database(cfg, |db| {
            diesel::insert_into(dsl::seen_users)
                .values(&new_seen)
                .on_conflict((dsl::server_addr, dsl::channel, dsl::nick))
                .do_update()
                .set((dsl::message.eq(content), dsl::time.eq(&now)))
                .execute(db)?;
            Ok(())
        })?;

        // Check for command
        if content.to_lowercase().starts_with(".seen ") {
            if private {
                srv.send_privmsg(target, "The .seen command can only be used in channels.")?;
                return Ok(());
            }

            if !super::module_enabled_channel(cfg, target, "seen") {
                return Ok(());
            }

            let query_nick = content[".seen ".len()..].trim();
            if query_nick.is_empty() {
                return Ok(());
            }

            if query_nick.to_lowercase() == source_nick.to_lowercase() {
                srv.send_privmsg(target, &format!("{}: that is you, you fucker", source_nick))?;
                return Ok(());
            }

            let seen_entry = super::with_database(cfg, |db| {
                Ok(dsl::seen_users
                    .filter(dsl::server_addr.eq(&cfg.address))
                    .filter(dsl::channel.eq(target))
                    .filter(lower(dsl::nick).eq(query_nick.to_lowercase()))
                    .order_by(dsl::time.desc())
                    .first::<models::SeenUser>(db)
                    .optional()?)
            })?;

            if let Some(seen) = seen_entry {
                // Calculate time diff
                let seen_time = match chrono::DateTime::parse_from_rfc3339(&seen.time) {
                    Ok(t) => t.with_timezone(&Utc),
                    Err(_) => return Ok(()), // Should not happen if we write correct format
                };
                let _duration = Utc::now().signed_duration_since(seen_time);

                // Format duration
                let time_str = format_human(seen_time);
                let suffix = if time_str == "just now" { "" } else { " ago" };

                let response = format!(
                    "{}: {} was last seen in {} {}{}: <{}> {}",
                    source_nick, seen.nick, target, time_str, suffix, seen.nick, seen.message
                );
                srv.send_privmsg(target, &response)?;
            } else {
                srv.send_privmsg(
                    target,
                    &format!(
                        "{}: I haven't seen {} in this channel yet.",
                        source_nick, query_nick
                    ),
                )?;
            }
        }
    }

    Ok(())
}

fn format_human(seen_time: chrono::DateTime<Utc>) -> String {
    let duration = Utc::now().signed_duration_since(seen_time);
    let ht = HumanTime::from(duration);
    let output = ht.to_text_en(Accuracy::Precise, Tense::Past);
    if let Some(seconds_pos) = output.rfind(" seconds, ") {
        let after_seconds = &output[seconds_pos + " seconds, ".len()..];
        if after_seconds.starts_with(char::is_numeric) {
            &output[..seconds_pos + " seconds".len()]
        } else {
            &output
        }
    } else {
        &output
    }
    .to_string()
}

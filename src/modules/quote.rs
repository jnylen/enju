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
use diesel;
use diesel::prelude::*;
use irc::client::prelude::*;
use irc::client::Sender;
use rand::{seq::SliceRandom, thread_rng};
use slog::Logger;

use crate::config::ServerCfg;
use crate::errors::*;
use crate::models;
use crate::schema;
use schema::quotes::dsl as q_dsl;

diesel::define_sql_function!(fn lower(x: diesel::sql_types::Text) -> diesel::sql_types::Text);

pub fn handle_addquote(
    cfg: &ServerCfg,
    _srv: &Sender,
    _log: &Logger,
    msg: &Message,
    args: &str,
) -> Result<String> {
    let target = msg.response_target().unwrap();
    if target == msg.source_nickname().unwrap() {
        return Ok("\x02[quote]\x02 Quotes can only be added in channels.".into());
    }

    let mut parts = args.splitn(2, ' ');
    let nick = match parts.next() {
        Some(n) if !n.is_empty() => n,
        _ => return Ok("\x02[quote]\x02 Usage: .addquote nick quote".into()),
    };
    let quote_text = match parts.next() {
        Some(q) if !q.is_empty() => q,
        _ => return Ok("\x02[quote]\x02 Usage: .addquote nick quote".into()),
    };

    let new_quote = models::NewQuote {
        server_addr: &cfg.address,
        channel: target,
        nick,
        quote: quote_text,
        created_at: &Utc::now().to_rfc3339(),
        added_by: msg.source_nickname().unwrap(),
    };

    super::with_database(cfg, |db| {
        diesel::insert_into(q_dsl::quotes)
            .values(&new_quote)
            .execute(db)?;
        Ok(())
    })?;

    Ok(format!("\x02[quote]\x02 Quote added for {}.", nick))
}

pub fn handle_delquote(
    cfg: &ServerCfg,
    _srv: &Sender,
    _log: &Logger,
    msg: &Message,
    args: &str,
) -> Result<String> {
    let target = msg.response_target().unwrap();
    if target == msg.source_nickname().unwrap() {
        return Ok("\x02[quote]\x02 Quotes can only be deleted in channels.".into());
    }

    let mut parts = args.splitn(2, ' ');
    let nick = match parts.next() {
        Some(n) if !n.is_empty() => n,
        _ => return Ok("\x02[quote]\x02 Usage: .delquote nick number".into()),
    };
    let number = match parts.next().and_then(|n| n.parse::<usize>().ok()) {
        Some(n) if n > 0 => n,
        _ => return Ok("\x02[quote]\x02 Usage: .delquote nick number".into()),
    };

    let quotes = super::with_database(cfg, |db| {
        Ok(q_dsl::quotes
            .filter(q_dsl::server_addr.eq(&cfg.address))
            .filter(q_dsl::channel.eq(target))
            .filter(lower(q_dsl::nick).eq(nick.to_lowercase()))
            .order_by(q_dsl::id.asc())
            .load::<models::Quote>(db)?)
    })?;

    if let Some(quote_to_del) = quotes.get(number - 1) {
        super::with_database(cfg, |db| {
            diesel::delete(q_dsl::quotes.filter(q_dsl::id.eq(quote_to_del.id))).execute(db)?;
            Ok(())
        })?;
        Ok(format!(
            "\x02[quote]\x02 Quote {} for {} deleted.",
            number, nick
        ))
    } else {
        Ok(format!(
            "\x02[quote]\x02 No quote #{} found for {}.",
            number, nick
        ))
    }
}

pub fn handle_quote(
    cfg: &ServerCfg,
    _srv: &Sender,
    _log: &Logger,
    msg: &Message,
    args: &str,
) -> Result<String> {
    let target = msg.response_target().unwrap();
    if target == msg.source_nickname().unwrap() {
        return Ok("\x02[quote]\x02 Quotes can only be viewed in channels.".into());
    }

    let mut parts = args.splitn(2, ' ');
    let nick = match parts.next() {
        Some(n) if !n.is_empty() => n,
        _ => return Ok("\x02[quote]\x02 Usage: .quote nick [number]".into()),
    };
    let number = parts.next().and_then(|n| n.parse::<usize>().ok());

    let quotes = super::with_database(cfg, |db| {
        Ok(q_dsl::quotes
            .filter(q_dsl::server_addr.eq(&cfg.address))
            .filter(q_dsl::channel.eq(target))
            .filter(lower(q_dsl::nick).eq(nick.to_lowercase()))
            .order_by(q_dsl::id.asc())
            .load::<models::Quote>(db)?)
    })?;

    if quotes.is_empty() {
        return Ok(format!("\x02[quote]\x02 No quotes found for {}.", nick));
    }

    let total = quotes.len();
    if let Some(n) = number {
        if let Some(q) = quotes.get(n - 1) {
            Ok(format!(
                "\x02[quote]\x02 ({}/{}) <{}> {}",
                n, total, nick, q.quote
            ))
        } else {
            Ok(format!(
                "\x02[quote]\x02 No quote #{} found for {}.",
                n, nick
            ))
        }
    } else {
        let mut rng = thread_rng();
        if let Some(q) = quotes.choose(&mut rng) {
            let idx = quotes.iter().position(|x| x.id == q.id).unwrap() + 1;
            Ok(format!(
                "\x02[quote]\x02 ({}/{}) <{}> {}",
                idx, total, nick, q.quote
            ))
        } else {
            unreachable!()
        }
    }
}

pub fn handle_anyquote(
    cfg: &ServerCfg,
    _srv: &Sender,
    _log: &Logger,
    msg: &Message,
    _args: &str,
) -> Result<String> {
    let target = msg.response_target().unwrap();
    if target == msg.source_nickname().unwrap() {
        return Ok("\x02[quote]\x02 Quotes can only be viewed in channels.".into());
    }

    let all_quotes = super::with_database(cfg, |db| {
        Ok(q_dsl::quotes
            .filter(q_dsl::server_addr.eq(&cfg.address))
            .filter(q_dsl::channel.eq(target))
            .order_by(q_dsl::id.asc())
            .load::<models::Quote>(db)?)
    })?;

    if all_quotes.is_empty() {
        return Ok("\x02[quote]\x02 No quotes found in this channel.".into());
    }

    let mut rng = thread_rng();
    if let Some(selected_quote) = all_quotes.choose(&mut rng) {
        // Get all quotes for this nick to find index and total
        let nick_quotes = super::with_database(cfg, |db| {
            Ok(q_dsl::quotes
                .filter(q_dsl::server_addr.eq(&cfg.address))
                .filter(q_dsl::channel.eq(target))
                .filter(lower(q_dsl::nick).eq(selected_quote.nick.to_lowercase()))
                .order_by(q_dsl::id.asc())
                .load::<models::Quote>(db)?)
        })?;

        let total = nick_quotes.len();
        let idx = nick_quotes
            .iter()
            .position(|q| q.id == selected_quote.id)
            .unwrap()
            + 1;
        Ok(format!(
            "{}: ({}/{}) {}",
            selected_quote.nick, idx, total, selected_quote.quote
        ))
    } else {
        unreachable!()
    }
}

pub fn handle_join(
    cfg: &ServerCfg,
    srv: &Sender,
    _log: &Logger,
    channel: &str,
    nick: &str,
) -> Result<()> {
    let quotes = super::with_database(cfg, |db| {
        Ok(q_dsl::quotes
            .filter(q_dsl::server_addr.eq(&cfg.address))
            .filter(q_dsl::channel.eq(channel))
            .filter(lower(q_dsl::nick).eq(nick.to_lowercase()))
            .order_by(q_dsl::id.asc())
            .load::<models::Quote>(db)?)
    })?;

    if !quotes.is_empty() {
        let total = quotes.len();
        let mut rng = thread_rng();
        if let Some(q) = quotes.choose(&mut rng) {
            let idx = quotes.iter().position(|x| x.id == q.id).unwrap() + 1;
            // ImoutoBot welcomes Sxem (68 / 120): <Sxem> i am able to cry and poop at the same time np
            let welcome_msg = format!(
                "welcomes {} ({} / {}): <{}> {}",
                nick, idx, total, nick, q.quote
            );
            srv.send_notice(channel, &welcome_msg)?;
        }
    }

    Ok(())
}

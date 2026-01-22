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
// but without ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with Enju.  If not, see <http://www.gnu.org/licenses/>.

use diesel;
use diesel::prelude::*;
use irc::client::Sender;
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use slog::Logger;

use crate::config::{Config, ServerCfg};
use crate::errors::*;
use crate::models;
use crate::schema;
use schema::listenbrainz_cache::dsl as lb_dsl;

#[derive(Deserialize, Debug)]
struct ListenBrainzResponse {
    payload: ListenBrainzPayload,
}

#[derive(Deserialize, Debug)]
struct ListenBrainzPayload {
    playing_now: bool,
    #[serde(rename = "user_id")]
    #[allow(dead_code)]
    user_id: String,
    listens: Vec<Listen>,
}

#[derive(Deserialize, Debug)]
struct Listen {
    track_metadata: TrackMetadata,
}

#[derive(Deserialize, Debug)]
struct TrackMetadata {
    track_name: String,
    artist_name: String,
    #[allow(dead_code)]
    release_name: Option<String>,
    additional_info: Option<AdditionalInfo>,
}

#[derive(Deserialize, Debug)]
struct AdditionalInfo {
    #[serde(rename = "recording_mbid")]
    recording_mbid: Option<String>,
}

pub fn init(cfg: &Config, log: &Logger) -> Result<()> {
    let mut lb = super::LISTENBRAINZ_CACHE.write();
    for srv in &cfg.servers {
        let listenbrainz_users = super::with_database(srv, |db| {
            Ok(lb_dsl::listenbrainz_cache
                .filter(lb_dsl::server.eq(&srv.address))
                .load::<models::ListenBrainz>(db)?)
        })?;

        info!(log, "ListenBrainz cache: {:?}", &listenbrainz_users);
        for q in listenbrainz_users {
            lb.insert((srv.address.clone(), q.nick.clone()), q.listenbrainz_user);
        }
        lb.shrink_to_fit();
    }
    Ok(())
}

pub fn handle(
    cfg: &ServerCfg,
    _srv: &Sender,
    log: &Logger,
    msg: &str,
    nick: &str,
) -> Result<String> {
    let listenbrainz_user = {
        if msg.is_empty() {
            if let Some(cached) = super::LISTENBRAINZ_CACHE
                .read()
                .get(&(cfg.address.clone(), nick.to_owned()))
            {
                cached.clone()
            } else {
                return Ok("\x02[np]\x02 You have never used `.np` before, try `.help np`".into());
            }
        } else {
            let new_user = msg.trim().to_owned();

            // Update cache and DB
            let mut cache = super::LISTENBRAINZ_CACHE.write();
            if let Some(cached_user) = cache.get(&(cfg.address.clone(), nick.to_owned())).cloned() {
                if cached_user.to_lowercase() != new_user.to_lowercase() {
                    trace!(log, "Updating ListenBrainz cache/DB");
                    cache.remove(&(cfg.address.clone(), nick.to_owned()));
                    cache.insert((cfg.address.clone(), nick.to_owned()), new_user.clone());
                    drop(cache);

                    // Update database (don't fail if this errors)
                    let _ = super::with_database(cfg, |db| {
                        diesel::update(
                            lb_dsl::listenbrainz_cache
                                .filter(lb_dsl::server.eq(&cfg.address))
                                .filter(lb_dsl::nick.eq(nick)),
                        )
                        .set(lb_dsl::listenbrainz_user.eq(new_user.clone()))
                        .execute(db)?;
                        Ok(())
                    });
                } else {
                    trace!(log, "No ListenBrainz user update needed")
                }
            } else {
                trace!(log, "Inserting into ListenBrainz cache/DB");
                cache.insert((cfg.address.clone(), nick.to_owned()), new_user.clone());
                drop(cache);

                // Insert into database (don't fail if this errors)
                let new = models::NewListenBrainz {
                    server: &cfg.address,
                    nick: nick,
                    listenbrainz_user: &*new_user,
                };
                let _ = super::with_database(cfg, |db| {
                    diesel::insert_into(schema::listenbrainz_cache::table)
                        .values(&new)
                        .execute(db)?;
                    Ok(())
                });
            }
            new_user
        }
    };

    let client = Client::new();
    let url = format!(
        "https://api.listenbrainz.org/1/user/{}/playing-now",
        listenbrainz_user
    );

    let response = client.get(&url).send().map_err(|e| {
        debug!(log, "ListenBrainz API connection error: {:?}", e);
        e
    })?;

    let status = response.status();
    if !status.is_success() {
        let err: Value = response
            .json()
            .unwrap_or_else(|_| json!({"error": format!("HTTP {}", status)}));
        if let Some(msg) = err.pointer("/error") {
            return Ok(format!("\x02[np]\x02 ListenBrainz error: {}", msg));
        }
        return Ok("\x02[np]\x02 Failed to query ListenBrainz API".into());
    }

    let res: ListenBrainzResponse = response.json()?;

    if !res.payload.playing_now {
        return Ok(format!(
            "\x02[np]\x02 {} is currently not playing anything",
            nick
        ));
    }

    if let Some(listen) = res.payload.listens.first() {
        let track_name = &listen.track_metadata.track_name;
        let artist_name = &listen.track_metadata.artist_name;

        // Create MusicBrainz link if recording_mbid is available
        let mb_link = if let Some(ref additional_info) = listen.track_metadata.additional_info {
            if let Some(ref recording_mbid) = additional_info.recording_mbid {
                format!("https://musicbrainz.org/recording/{}", recording_mbid)
            } else {
                "".to_string()
            }
        } else {
            "".to_string()
        };

        if !mb_link.is_empty() {
            Ok(format!(
                "\x02[np]\x02 {} is currently playing {} by {} | {}",
                nick, track_name, artist_name, mb_link
            ))
        } else {
            Ok(format!(
                "\x02[np]\x02 {} is currently playing {} by {}",
                nick, track_name, artist_name
            ))
        }
    } else {
        Ok(format!(
            "\x02[np]\x02 {} is currently not playing anything",
            nick
        ))
    }
}

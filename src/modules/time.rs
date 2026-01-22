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
use chrono_tz::Tz;
use irc::client::Sender;
use reqwest::blocking::Client;
use serde::Deserialize;
use slog::Logger;

use crate::config::ServerCfg;
use crate::errors::*;
use crate::models;
use crate::schema;

#[derive(Deserialize, Debug)]
struct TimeResponse {
    location: Location,
}

#[derive(Deserialize, Debug)]
struct Location {
    name: String,
    country: String,
    tz_id: String,
    localtime: String,
}

pub fn handle(
    cfg: &ServerCfg,
    _srv: &Sender,
    log: &Logger,
    msg: &str,
    nick: &str,
) -> Result<String> {
    let location = if msg.is_empty() {
        if let Some(cached) = super::LOCATION_CACHE
            .read()
            .get(&(cfg.address.clone(), nick.to_owned()))
        {
            cached.clone()
        } else {
            return Ok("\x02[time]\x02 You have never used `.time` or `.weather` before, try `.time <location>`".into());
        }
    } else {
        let new_loc = msg.trim().to_owned();
        // Potentially update the cache and DB
        let mut cache = super::LOCATION_CACHE.write();
        if let Some(cached_loc) = cache.get(&(cfg.address.clone(), nick.to_owned())).cloned() {
            // Only update if the location actually changed
            if cached_loc.to_lowercase() != new_loc.to_lowercase() {
                trace!(log, "Updating Cache/DB");
                cache.remove(&(cfg.address.clone(), nick.to_owned()));
                cache.insert((cfg.address.clone(), nick.to_owned()), new_loc.clone());
                drop(cache);

                super::with_database(cfg, |db| {
                    use crate::schema::location_cache::dsl as lc_dsl;
                    use diesel::prelude::*;
                    diesel::update(
                        lc_dsl::location_cache
                            .filter(lc_dsl::server.eq(&cfg.address))
                            .filter(lc_dsl::nick.eq(nick)),
                    )
                    .set(lc_dsl::location.eq(new_loc.clone()))
                    .execute(db)?;
                    Ok(())
                })?;
            }
        } else {
            trace!(log, "Inserting into Cache/DB");
            cache.insert((cfg.address.clone(), nick.to_owned()), new_loc.clone());
            drop(cache);

            let new = models::NewLocation {
                server: &cfg.address,
                nick: nick,
                location: &*new_loc,
            };
            super::with_database(cfg, |db| {
                use diesel::prelude::*;
                diesel::insert_into(schema::location_cache::table)
                    .values(&new)
                    .execute(db)?;
                Ok(())
            })?;
        }
        new_loc
    };

    // Query WeatherAPI.com
    let client = Client::new();
    let api_key = if let Some(ref key) = cfg.weather_secret {
        key
    } else {
        return Ok("\x02[time]\x02 Weather API key not configured".into());
    };

    let url = format!(
        "http://api.weatherapi.com/v1/timezone.json?key={}&q={}",
        api_key, location
    );

    let response = client.get(&url).send()?;
    if !response.status().is_success() {
        return Ok("\x02[time]\x02 Failed to query timezone API".into());
    }

    let res: TimeResponse = response.json()?;

    // Parse localtime "2024-12-22 14:05"
    let time_part = res.location.localtime.split(' ').last().unwrap_or("");

    // Get timezone offset using chrono-tz
    let offset_formatted = if let Ok(tz) = res.location.tz_id.parse::<Tz>() {
        let now = Utc::now().with_timezone(&tz);
        let offset = now.format("%:z").to_string(); // e.g. "+01:00"
        let sign = &offset[0..1];
        let hours = offset[1..3].trim_start_matches('0');
        let minutes = &offset[4..6];

        if hours.is_empty() && minutes == "00" {
            "UTC".to_string()
        } else {
            let mut res = format!("UTC{}{}", sign, if hours.is_empty() { "0" } else { hours });
            if minutes != "00" {
                res.push(':');
                res.push_str(minutes);
            }
            res
        }
    } else {
        res.location.tz_id.clone()
    };

    Ok(format!(
        "{}: Current time in {}, {} is {}. Timezone is {}",
        nick, res.location.name, res.location.country, time_part, offset_formatted
    ))
}

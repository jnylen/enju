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

use diesel;
use diesel::prelude::*;
use irc::client::Sender;
use regex::Regex;
use reqwest::blocking::Client;
use serde::Deserialize;
use serde_json::Value;
use slog::Logger;

use crate::config::{Config, ServerCfg};
use crate::errors::*;
use crate::models;
use crate::schema;
use schema::location_cache::dsl as lc_dsl;

#[derive(Deserialize, Debug)]
struct WeatherResponse {
    location: Location,
    current: Current,
    forecast: Option<Forecast>,
}

#[derive(Deserialize, Debug)]
struct Location {
    name: String,
    #[serde(rename = "region")]
    _region: String,
    country: String,
    #[serde(rename = "tz_id")]
    _tz_id: String,
}

#[derive(Deserialize, Debug)]
struct Current {
    temp_c: f64,
    condition: Condition,
    wind_kph: f64,
    humidity: f64,
    cloud: f64,
    #[serde(rename = "feelslike_c")]
    _feelslike_c: f64,
}

#[derive(Deserialize, Debug)]
struct Condition {
    text: String,
}

#[derive(Deserialize, Debug)]
struct Forecast {
    forecastday: Vec<ForecastDay>,
}

#[derive(Deserialize, Debug)]
struct ForecastDay {
    day: Day,
    hour: Vec<Hour>,
}

#[derive(Deserialize, Debug)]
struct Day {
    maxtemp_c: f64,
    mintemp_c: f64,
    maxwind_kph: f64,
    #[serde(rename = "totalprecip_mm")]
    _totalprecip_mm: f64,
    daily_chance_of_rain: f64,
    condition: Condition,
    avghumidity: f64,
}

#[derive(Deserialize, Debug)]
struct Hour {
    temp_c: f64,
    condition: Condition,
    wind_kph: f64,
    humidity: f64,
    cloud: f64,
    #[serde(rename = "feelslike_c")]
    _feelslike_c: f64,
    #[serde(rename = "chance_of_rain")]
    _chance_of_rain: f64,
}

// Read DB to get init values
pub fn init(cfg: &Config, log: &Logger) -> Result<()> {
    let mut lc = super::LOCATION_CACHE.write();
    for srv in &cfg.servers {
        let locations = super::with_database(srv, |db| {
            Ok(lc_dsl::location_cache
                .filter(lc_dsl::server.eq(&srv.address))
                .load::<models::Location>(db)?)
        })?;

        info!(log, "Location cache: {:?}", &locations);
        for q in locations {
            lc.insert((srv.address.clone(), q.nick.clone()), q.location);
        }
        lc.shrink_to_fit();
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
    let (range, hours, days, location) = {
        // Use last location
        if msg.is_empty() {
            (0..1, false, false, {
                if let Some(cached) = super::LOCATION_CACHE
                    .read()
                    .get(&(cfg.address.clone(), nick.to_owned()))
                {
                    cached.clone()
                } else {
                    return Ok("\x02[weather]\x02 You have never used `.weather` before, try `.help weather`".into());
                }
            })
        } else {
            // Only compile the regex once
            lazy_static! {
                static ref REGEX: Regex = Regex::new(
                    "\
                    \\s{0,}\
                    (?:\
                        (?:(?:(?P<range_x>\\d+)-(?P<range_y>\\d+))\
                             |(?P<digits>\\d+))\
                        \\s{0,}\
                        (?:(?P<h>h)|(?P<d>d))\
                        \\s{0,}\
                        (?P<inner_location>.+){0,1}\
                    )|\
                    (?P<outer_location>.+)"
                )
                .unwrap();
            }

            let captures = if let Some(caps) = REGEX.captures(&msg[1..]) {
                trace!(log, "Weather captures: {:?}", caps);
                caps
            } else {
                debug!(log, "No captures");
                return Ok(
                    "\x02[weather]\x02 Invalid `.weather` syntax, try: `.help weather`".into(),
                );
            };

            let range = if let Some(d) = captures.name("digits") {
                let n = d.as_str().parse::<usize>().unwrap();
                n..n + 1
            } else if let (Some(x), Some(y)) = (captures.name("range_x"), captures.name("range_y"))
            {
                let x = x.as_str().parse::<usize>().unwrap();
                let y = y.as_str().parse::<usize>().unwrap();
                x..y + 1
            } else {
                0..1
            };
            let h = captures.name("h").is_some() || captures.name("hours").is_some();
            let d = captures.name("d").is_some() || captures.name("days").is_some();
            if range.end > 168 && h || range.end > 7 && d {
                return Ok(
                    "\x02[weather]\x02 Weather data is only available for the next 168h or 7d."
                        .to_owned(),
                );
            }

            (
                range,
                h,
                d,
                match (
                    captures.name("inner_location"),
                    captures.name("outer_location"),
                ) {
                    (Some(loc), None) | (None, Some(loc)) => {
                        let new_loc = loc.as_str().trim().to_owned();
                        // Potentially update the cache and DB
                        let mut cache = super::LOCATION_CACHE.write();
                        if let Some(cached_loc) =
                            cache.get(&(cfg.address.clone(), nick.to_owned())).cloned()
                        {
                            // Only update if the location actually changed
                            if cached_loc.to_lowercase() != new_loc.to_lowercase() {
                                trace!(log, "Updating Cache/DB");
                                cache.remove(&(cfg.address.clone(), nick.to_owned()));
                                cache.insert(
                                    (cfg.address.clone(), nick.to_owned()),
                                    new_loc.clone(),
                                );
                                drop(cache);

                                super::with_database(cfg, |db| {
                                    diesel::update(
                                        lc_dsl::location_cache
                                            .filter(lc_dsl::server.eq(&cfg.address))
                                            .filter(lc_dsl::nick.eq(nick)),
                                    )
                                    .set(lc_dsl::location.eq(new_loc.clone()))
                                    .execute(db)?;
                                    Ok(())
                                })?;
                            } else {
                                trace!(log, "No location update needed")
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
                                diesel::insert_into(schema::location_cache::table)
                                    .values(&new)
                                    .execute(db)?;
                                Ok(())
                            })?;
                        }
                        new_loc
                    }
                    (Some(_), Some(_)) => unreachable!(),
                    (None, None) => {
                        let cache = super::LOCATION_CACHE.read();
                        if let Some(cached_loc) =
                            cache.get(&(cfg.address.clone(), nick.to_owned())).cloned()
                        {
                            cached_loc
                        } else {
                            debug!(log, "No location found");
                            return Ok(
                                "\x02[weather]\x02 Invalid `.weather` syntax, try: `.help weather`"
                                    .into(),
                            );
                        }
                    }
                },
            )
        }
    };

    // Query WeatherAPI.com
    let client = Client::new();
    let api_key = if let Some(ref key) = cfg.weather_secret {
        key
    } else {
        return Ok("\x02[weather]\x02 Weather API key not configured".into());
    };
    let days_to_fetch = if days {
        (range.end + 1).max(1)
    } else if hours {
        (range.end / 24 + 1).max(1)
    } else {
        1
    };
    let url = format!(
        "http://api.weatherapi.com/v1/forecast.json?key={}&q={}&days={}&aqi=no&alerts=no",
        api_key, location, days_to_fetch
    );

    let response = client.get(&url).send()?;
    if !response.status().is_success() {
        let err: Value = response.json()?;
        if let Some(msg) = err.pointer("/error/message").and_then(|m| m.as_str()) {
            return Ok(format!("\x02[weather]\x02 WeatherAPI error: {}", msg));
        }
        return Ok("\x02[weather]\x02 Failed to query weather API".into());
    }

    let res: WeatherResponse = response.json()?;
    let reverse_location = format!("{}, {}", res.location.name, res.location.country);

    let mut formatted = String::from("\x02[weather]\x02 ");
    if range.start == range.end.saturating_sub(1) && range.start == 0 {
        if days {
            let data = &res.forecast.as_ref().unwrap().forecastday[0];
            formatted.push_str(&format!("Today's weather in {} is ", reverse_location));
            formatted.push_str(&format!(
                "{}: \x02{}…{}\x02°C; ",
                data.day.condition.text.to_lowercase(),
                data.day.mintemp_c,
                data.day.maxtemp_c
            ));
            formatted.push_str(&format!("{}% humidity; ", data.day.avghumidity));
            formatted.push_str(&format!(
                "{}% chance of rain; ",
                data.day.daily_chance_of_rain
            ));
            formatted.push_str(&format!("{}km/h max wind speed", data.day.maxwind_kph));
        } else {
            let data = &res.current;
            formatted.push_str(&format!("Current weather in {} is ", reverse_location));
            formatted.push_str(&format!(
                "{}: \x02{}\x02°C; ",
                data.condition.text.to_lowercase(),
                data.temp_c
            ));
            formatted.push_str(&format!(
                "{}% cloud cover, {}% humidity; ",
                data.cloud, data.humidity
            ));
            formatted.push_str(&format!("{}km/h wind speed", data.wind_kph));
        }
    } else if range.start == range.end.saturating_sub(1) {
        if days {
            if let Some(ref forecast) = res.forecast {
                if let Some(data) = forecast.forecastday.get(range.start) {
                    formatted.push_str(&format!(
                        "Weather in {}d in {} is ",
                        range.start, reverse_location
                    ));
                    formatted.push_str(&format!(
                        "{}: \x02{}…{}\x02°C; ",
                        data.day.condition.text.to_lowercase(),
                        data.day.mintemp_c,
                        data.day.maxtemp_c
                    ));
                    formatted.push_str(&format!("{}% humidity; ", data.day.avghumidity));
                    formatted.push_str(&format!(
                        "{}% chance of rain; ",
                        data.day.daily_chance_of_rain
                    ));
                    formatted.push_str(&format!("{}km/h max wind speed", data.day.maxwind_kph));
                }
            }
        } else {
            // Hourly
            if let Some(ref forecast) = res.forecast {
                let day_idx = range.start / 24;
                let hour_idx = range.start % 24;
                if let Some(day) = forecast.forecastday.get(day_idx) {
                    if let Some(data) = day.hour.get(hour_idx) {
                        formatted.push_str(&format!(
                            "Weather in {}h in {} is ",
                            range.start, reverse_location
                        ));
                        formatted.push_str(&format!(
                            "{}: \x02{}\x02°C; ",
                            data.condition.text.to_lowercase(),
                            data.temp_c
                        ));
                        formatted.push_str(&format!(
                            "{}% cloud cover, {}% humidity; ",
                            data.cloud, data.humidity
                        ));
                        formatted.push_str(&format!("{}km/h wind speed", data.wind_kph));
                    }
                }
            }
        }
    } else {
        if hours {
            formatted.push_str(&format!(
                "Weather in the next {}-{}h in {}: ",
                range.start, range.end, reverse_location
            ));
            if let Some(ref forecast) = res.forecast {
                for i in range.start..range.end + 1 {
                    let day_idx = i / 24;
                    let hour_idx = i % 24;
                    if let Some(day) = forecast.forecastday.get(day_idx) {
                        if let Some(data) = day.hour.get(hour_idx) {
                            formatted.push_str(&format!(
                                "\x02{}:\x02 {}: \x02{}\x02°C; ",
                                i,
                                data.condition.text.to_lowercase(),
                                data.temp_c
                            ));
                            if i != range.end {
                                formatted.push_str("--- ");
                            }
                        }
                    }
                }
            }
        } else {
            formatted.push_str(&format!(
                "Weather in the next {}-{}d in {}: ",
                range.start, range.end, reverse_location
            ));
            if let Some(ref forecast) = res.forecast {
                for i in range.start..range.end + 1 {
                    if let Some(data) = forecast.forecastday.get(i) {
                        formatted.push_str(&format!(
                            "\x02{}:\x02 {}: \x02{}…{}\x02°C; ",
                            i,
                            data.day.condition.text.to_lowercase(),
                            data.day.mintemp_c,
                            data.day.maxtemp_c
                        ));
                        if i != range.end {
                            formatted.push_str("--- ");
                        }
                    }
                }
            }
        }
    }

    Ok(formatted)
}

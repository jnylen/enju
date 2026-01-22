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

use reqwest::blocking::Client;
use serde::Deserialize;
use std::net::IpAddr;

use crate::config::ServerCfg;
use crate::errors::*;

#[derive(Deserialize, Debug)]
pub struct OmdbResponse {
    #[serde(rename = "Title")]
    pub title: Option<String>,
    #[serde(rename = "Year")]
    pub year: Option<String>,
    #[serde(rename = "imdbRating")]
    pub imdb_rating: Option<String>,
    #[serde(rename = "Type")]
    pub type_: Option<String>,
    #[serde(rename = "totalSeasons")]
    pub total_seasons: Option<String>,
    #[serde(rename = "imdbID")]
    pub imdb_id: Option<String>,
    #[serde(rename = "Response")]
    pub response: String,
    #[serde(rename = "Error")]
    pub error: Option<String>,
}

pub fn handle_command(cfg: &ServerCfg, query: &str, nick: &str) -> Result<String> {
    if cfg.omdb_key.is_none() {
        return Err(Error::from("OMDB API key not configured".to_string()));
    }

    let client = Client::builder()
        .local_address("0.0.0.0".parse::<IpAddr>().unwrap())
        .build()?;

    let url = format!(
        "http://www.omdbapi.com/?t={}&apikey={}",
        query,
        cfg.omdb_key.as_ref().unwrap()
    );

    let resp: OmdbResponse = client.get(&url).send()?.json()?;

    if resp.response == "False" {
        return Ok(format!(
            "{}: Error: {}",
            nick,
            resp.error.unwrap_or_else(|| "Unknown error".to_string())
        ));
    }

    let mut output = format!("{}: {}", nick, format_response(&resp));
    if let Some(id) = &resp.imdb_id {
        output.push_str(&format!(" - https://www.imdb.com/title/{}/", id));
    }
    Ok(output)
}

pub fn handle_url(cfg: &ServerCfg, id: &str) -> Result<String> {
    if cfg.omdb_key.is_none() {
        return Err(Error::from("OMDB API key not configured".to_string()));
    }

    let client = Client::builder()
        .local_address("0.0.0.0".parse::<IpAddr>().unwrap())
        .build()?;

    let url = format!(
        "http://www.omdbapi.com/?i={}&apikey={}",
        id,
        cfg.omdb_key.as_ref().unwrap()
    );

    let resp: OmdbResponse = client.get(&url).send()?.json()?;

    if resp.response == "False" {
        return Err(Error::from(
            resp.error.unwrap_or_else(|| "Unknown error".to_string()),
        ));
    }

    Ok(format!("\x02[imdb]\x02 {}", format_response(&resp)))
}

fn format_response(resp: &OmdbResponse) -> String {
    let title = resp.title.as_deref().unwrap_or("Unknown Title");
    let year = resp.year.as_deref().unwrap_or("Unknown Year");
    let rating = resp.imdb_rating.as_deref().unwrap_or("N/A");

    let mut output = format!("{} \x02({})\x02 ({}/10)", title, year, rating);

    if let Some(type_) = &resp.type_ {
        if type_ == "series" {
            if let Some(seasons) = &resp.total_seasons {
                output.push_str(&format!(" | {} seasons", seasons));
            }
        }
    }

    output
}

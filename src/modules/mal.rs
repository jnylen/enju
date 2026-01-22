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

const USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/39.0.2171.27 Safari/537.36";

#[derive(Deserialize, Debug)]
struct JikanResponse<T> {
    data: T,
}

#[derive(Deserialize, Debug)]
struct Anime {
    mal_id: u32,
    title: String,
    #[serde(rename = "type")]
    type_: Option<String>,
    episodes: Option<u32>,
    status: Option<String>,
}

#[derive(Deserialize, Debug)]
struct Manga {
    mal_id: u32,
    title: String,
    #[serde(rename = "type")]
    type_: Option<String>,
    volumes: Option<u32>,
    chapters: Option<u32>,
    status: Option<String>,
}

#[derive(Deserialize, Debug)]
struct IdsMoeResponse {
    myanimelist: Option<u32>,
    anilist: Option<u32>,
    anidb: Option<u32>,
    kitsu: Option<u32>,
}

#[derive(Deserialize, Debug)]
struct WikidataResponse {
    results: WikidataResults,
}

#[derive(Deserialize, Debug)]
struct WikidataResults {
    bindings: Vec<WikidataBinding>,
}

#[derive(Deserialize, Debug)]
struct WikidataBinding {
    mal: Option<WikidataValue>,
    anidb: Option<WikidataValue>,
    anilist: Option<WikidataValue>,
    kitsu: Option<WikidataValue>,
}

#[derive(Deserialize, Debug)]
struct WikidataValue {
    value: String,
}

#[derive(Deserialize, Debug)]
struct KitsuApiData {
    id: String,
}

#[derive(Deserialize, Debug)]
struct KitsuApiResponse {
    data: Vec<KitsuApiData>,
}

pub fn handle_anime_command(_cfg: &ServerCfg, query: &str, nick: &str) -> Result<String> {
    let client = Client::builder()
        .local_address("0.0.0.0".parse::<IpAddr>().unwrap())
        .build()?;

    let url = "https://api.jikan.moe/v4/anime";
    let resp: JikanResponse<Vec<Anime>> = client
        .get(url)
        .header("User-Agent", USER_AGENT)
        .query(&[("q", query), ("limit", "1")])
        .send()?
        .json()?;

    if resp.data.is_empty() {
        return Ok(format!("{}: No results found.", nick));
    }

    let anime = &resp.data[0];
    let (_, anidb, anilist, kitsu) = fetch_ids_moe(_cfg, &client, "mal", &anime.mal_id.to_string());
    Ok(format!(
        "{}: {}",
        nick,
        format_anime(anime, anidb, anilist, kitsu, true)
    ))
}

pub fn handle_manga_command(_cfg: &ServerCfg, query: &str, nick: &str) -> Result<String> {
    let client = Client::builder()
        .local_address("0.0.0.0".parse::<IpAddr>().unwrap())
        .build()?;

    let url = "https://api.jikan.moe/v4/manga";
    let resp: JikanResponse<Vec<Manga>> = client
        .get(url)
        .header("User-Agent", USER_AGENT)
        .query(&[("q", query), ("limit", "1")])
        .send()?
        .json()?;

    if resp.data.is_empty() {
        return Ok(format!("{}: No results found.", nick));
    }

    let manga = &resp.data[0];
    let mal_prop = "P4087";
    let (_, _, anilist, kitsu) = fetch_wikidata(&client, mal_prop, &manga.mal_id.to_string(), true);
    Ok(format!(
        "{}: {}",
        nick,
        format_manga(manga, anilist, kitsu, true)
    ))
}

pub fn handle_anime_url(_cfg: &ServerCfg, id: &str) -> Result<String> {
    let client = Client::builder()
        .local_address("0.0.0.0".parse::<IpAddr>().unwrap())
        .build()?;

    let url = format!("https://api.jikan.moe/v4/anime/{}", id);
    let resp: JikanResponse<Anime> = client
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .send()?
        .json()?;

    let (anidb, anilist, kitsu) = {
        let (_, anidb, anilist, kitsu) =
            fetch_ids_moe(_cfg, &client, "mal", &resp.data.mal_id.to_string());
        (anidb, anilist, kitsu)
    };
    Ok(format!(
        "\x02[mal]\x02 {}",
        format_anime(&resp.data, anidb, anilist, kitsu, false)
    ))
}

pub fn handle_manga_url(_cfg: &ServerCfg, id: &str) -> Result<String> {
    let client = Client::builder()
        .local_address("0.0.0.0".parse::<IpAddr>().unwrap())
        .build()?;

    let url = format!("https://api.jikan.moe/v4/manga/{}", id);
    let resp: JikanResponse<Manga> = client
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .send()?
        .json()?;

    let (anilist, kitsu) = {
        let mal_prop = "P4087";
        let (_, _, anilist, kitsu) =
            fetch_wikidata(&client, mal_prop, &resp.data.mal_id.to_string(), true);
        (anilist, kitsu)
    };
    Ok(format!(
        "\x02[mal]\x02 {}",
        format_manga(&resp.data, anilist, kitsu, false)
    ))
}

pub fn handle_anilist_url(_cfg: &ServerCfg, id: &str, is_manga: bool) -> Result<String> {
    let client = Client::builder()
        .local_address("0.0.0.0".parse::<IpAddr>().unwrap())
        .build()?;

    let (mal, anidb, _anilist, kitsu) = if is_manga {
        let prop = "P1174";
        fetch_wikidata(&client, prop, id, true)
    } else {
        fetch_ids_moe(_cfg, &client, "anilist", id)
    };

    if let Some(mal_id) = mal {
        let url = format!(
            "https://api.jikan.moe/v4/{}/{}",
            if is_manga { "manga" } else { "anime" },
            mal_id
        );
        if is_manga {
            let resp: JikanResponse<Manga> = client
                .get(&url)
                .header("User-Agent", USER_AGENT)
                .send()?
                .json()?;
            Ok(format!(
                "\x02[anilist]\x02 {}",
                format_manga(&resp.data, None, kitsu, true)
            ))
        } else {
            let resp: JikanResponse<Anime> = client
                .get(&url)
                .header("User-Agent", USER_AGENT)
                .send()?
                .json()?;
            Ok(format!(
                "\x02[anilist]\x02 {}",
                format_anime(&resp.data, anidb, None, kitsu, true)
            ))
        }
    } else {
        Err(Error::NoExtractableData)
    }
}

pub fn handle_kitsu_url(_cfg: &ServerCfg, id: &str, is_manga: bool) -> Result<String> {
    let client = Client::builder()
        .local_address("0.0.0.0".parse::<IpAddr>().unwrap())
        .build()?;

    let kitsu_id = if id.chars().all(|c| c.is_numeric()) {
        id.to_owned()
    } else {
        let type_str = if is_manga { "manga" } else { "anime" };
        let kitsu_url = format!(
            "https://kitsu.app/api/edge/{}?fields[{0}]=id&filter[slug]={}",
            type_str, id
        );
        let resp: KitsuApiResponse = client
            .get(&kitsu_url)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/vnd.api+json")
            .header("Content-Type", "application/vnd.api+json")
            .send()?
            .json()?;
        if let Some(data) = resp.data.get(0) {
            data.id.clone()
        } else {
            return Err(Error::NoExtractableData);
        }
    };

    let (mal, anidb, anilist, _kitsu) = if is_manga {
        let prop = "P11494";
        fetch_wikidata(&client, prop, &kitsu_id, true)
    } else {
        fetch_ids_moe(_cfg, &client, "kitsu", &kitsu_id)
    };

    if let Some(mal_id) = mal {
        let url = format!(
            "https://api.jikan.moe/v4/{}/{}",
            if is_manga { "manga" } else { "anime" },
            mal_id
        );
        if is_manga {
            let resp: JikanResponse<Manga> = client
                .get(&url)
                .header("User-Agent", USER_AGENT)
                .send()?
                .json()?;
            Ok(format!(
                "\x02[kitsu]\x02 {}",
                format_manga(&resp.data, anilist, None, true)
            ))
        } else {
            let resp: JikanResponse<Anime> = client
                .get(&url)
                .header("User-Agent", USER_AGENT)
                .send()?
                .json()?;
            Ok(format!(
                "\x02[kitsu]\x02 {}",
                format_anime(&resp.data, anidb, anilist, None, true)
            ))
        }
    } else {
        Err(Error::NoExtractableData)
    }
}

pub fn handle_anidb_url(_cfg: &ServerCfg, id: &str) -> Result<String> {
    let client = Client::builder()
        .local_address("0.0.0.0".parse::<IpAddr>().unwrap())
        .build()?;

    let (mal, _anidb, anilist, kitsu) = fetch_ids_moe(_cfg, &client, "anidb", id);

    if let Some(mal_id) = mal {
        let url = format!("https://api.jikan.moe/v4/anime/{}", mal_id);
        let resp: JikanResponse<Anime> = client
            .get(&url)
            .header("User-Agent", USER_AGENT)
            .send()?
            .json()?;
        Ok(format!(
            "\x02[anidb]\x02 {}",
            format_anime(&resp.data, None, anilist, kitsu, true)
        ))
    } else {
        Err(Error::NoExtractableData)
    }
}

fn fetch_ids_moe(
    cfg: &ServerCfg,
    client: &Client,
    source_platform: &str,
    source_id: &str,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let api_key = match cfg.ids_moe_api_key {
        Some(ref k) => k,
        None => return (None, None, None, None),
    };

    let url = format!(
        "https://api.ids.moe/ids/{}?p={}",
        source_id, source_platform
    );
    let resp: std::result::Result<IdsMoeResponse, String> = client
        .get(&url)
        .header("Authorization", format!("Bearer {}", api_key))
        .header("User-Agent", USER_AGENT)
        .send()
        .map_err(|e| e.to_string())
        .and_then(|r| {
            if r.status().is_success() {
                r.json().map_err(|e| e.to_string())
            } else {
                Err(format!("Status: {}", r.status()))
            }
        });

    match resp {
        Ok(r) => {
            let mal = r.myanimelist.map(|v| v.to_string());
            let anidb = r.anidb.map(|v| v.to_string());
            let anilist = r.anilist.map(|v| v.to_string());
            let kitsu = r.kitsu.map(|v| v.to_string());
            (mal, anidb, anilist, kitsu)
        }
        Err(_) => (None, None, None, None),
    }
}

fn fetch_wikidata(
    client: &Client,
    source_prop: &str,
    source_id: &str,
    is_manga: bool,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    let mal_prop = if is_manga { "P4087" } else { "P4086" };
    let anidb_prop = "P5646";
    let anilist_prop = if is_manga { "P1174" } else { "P1173" };
    let kitsu_prop = if is_manga { "P11494" } else { "P11495" };

    let query = format!(
        r#"SELECT ?mal ?anidb ?anilist ?kitsu WHERE {{
          ?item p:{source_prop}/ps:{source_prop} "{source_id}".
          OPTIONAL {{ ?item wdt:{mal_prop} ?mal. }}
          OPTIONAL {{ ?item wdt:{anidb_prop} ?anidb. }}
          OPTIONAL {{ ?item wdt:{anilist_prop} ?anilist. }}
          OPTIONAL {{ ?item wdt:{kitsu_prop} ?kitsu. }}
        }}"#
    );

    let url = "https://query.wikidata.org/sparql";

    let resp: std::result::Result<WikidataResponse, String> = client
        .get(url)
        .query(&[("query", &query)])
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/sparql-results+json")
        .send()
        .map_err(|e| e.to_string())
        .and_then(|r| r.json().map_err(|e| e.to_string()));

    match resp {
        Ok(r) => {
            if let Some(binding) = r.results.bindings.get(0) {
                let mal = binding.mal.as_ref().map(|v| v.value.clone());
                let anidb = binding.anidb.as_ref().map(|v| v.value.clone());
                let anilist = binding.anilist.as_ref().map(|v| v.value.clone());
                let kitsu = binding.kitsu.as_ref().map(|v| v.value.clone());
                (mal, anidb, anilist, kitsu)
            } else {
                (None, None, None, None)
            }
        }
        Err(_) => (None, None, None, None),
    }
}

fn format_anime(
    anime: &Anime,
    anidb: Option<String>,
    anilist: Option<String>,
    kitsu: Option<String>,
    show_mal_url: bool,
) -> String {
    let type_str = match anime.type_.as_deref() {
        Some("TV") => "TV Series",
        Some(t) => t,
        None => "Unknown",
    };
    let episodes = anime
        .episodes
        .map(|e| e.to_string())
        .unwrap_or_else(|| "?".to_string());
    let status = anime.status.as_deref().unwrap_or("Unknown status");

    let mut output = format!(
        "{} ({}, {} episodes) | {}",
        anime.title, type_str, episodes, status
    );

    if show_mal_url {
        output.push_str(&format!(" | https://huh.sh/mal/a{}", anime.mal_id));
    } else if let Some(id) = anidb {
        output.push_str(&format!(" | https://huh.sh/anidb/a{}", id));
    } else if let Some(id) = anilist {
        output.push_str(&format!(" | https://huh.sh/anilist/a{}", id));
    } else if let Some(id) = kitsu {
        output.push_str(&format!(" | https://huh.sh/kitsu/a{}", id));
    }

    output
}

fn format_manga(
    manga: &Manga,
    anilist: Option<String>,
    kitsu: Option<String>,
    show_mal_url: bool,
) -> String {
    let type_str = manga.type_.as_deref().unwrap_or("Manga");
    let volumes = manga
        .volumes
        .map(|v| v.to_string())
        .unwrap_or_else(|| "?".to_string());
    let chapters = manga
        .chapters
        .map(|c| c.to_string())
        .unwrap_or_else(|| "?".to_string());
    let status = manga.status.as_deref().unwrap_or("Unknown status");

    let mut output = format!(
        "{} ({}, {} vol., {} chap.) | {}",
        manga.title, type_str, volumes, chapters, status
    );

    if show_mal_url {
        output.push_str(&format!(" | https://huh.sh/mal/m{}", manga.mal_id));
    } else if let Some(id) = anilist {
        output.push_str(&format!(" | https://huh.sh/anilist/m{}", id));
    } else if let Some(id) = kitsu {
        output.push_str(&format!(" | https://huh.sh/kitsu/m{}", id));
    }

    output
}

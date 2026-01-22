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

use encoding::all::ISO_8859_1;
use encoding::label::encoding_from_whatwg_label;
use encoding::{DecoderTrap, Encoding};
use html5ever;
use html5ever::tendril::TendrilSink;
use humansize::{format_size, BINARY};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use mime::Mime;
use percent_encoding::percent_decode;
use reqwest::blocking::Client;
use reqwest::header::{HeaderMap, CONTENT_LENGTH, CONTENT_TYPE};
use reqwest::Url;
use serde_json::Value;
use urlshortener::{client::UrlShortener, providers::Provider};
use wolfram_alpha::query;

use std::borrow::Borrow;
use std::io::{Cursor, Read};
use std::net::IpAddr;

use super::imdb;
use super::mal;
use super::module_enabled_channel;
use crate::config::ServerCfg;
use crate::errors::*;

const USER_AGENT: &str = "enju/0.1 (https://github.com/ParadoxSpiral/enju)";

pub fn handle(
    cfg: &ServerCfg,
    url: Url,
    target: &str,
    regex_match: bool,
    _msg: &str,
) -> Result<String> {
    handle_inner(cfg, url, target, regex_match)
}

fn handle_inner(cfg: &ServerCfg, url: Url, target: &str, regex_match: bool) -> Result<String> {
    let client = Client::builder()
        .local_address("0.0.0.0".parse::<IpAddr>().unwrap())
        .build()?;

    let domain = match url.domain() {
        Some(d) => d.to_owned(),
        None => return handle_generic(&client, &url),
    };
    let sign = if regex_match { "┗━ " } else { "" };

    // Invoke either site specific or generic handler
    if module_enabled_channel(cfg, target, "youtube")
        && (domain.ends_with("youtube.com") || domain.ends_with("youtu.be"))
    {
        let path = url.path_segments().unwrap().last().unwrap();
        let mut query = url.query_pairs();
        if path == "watch" || domain.ends_with("youtu.be") {
            let resp: Value = if domain.ends_with("youtube.com") {
                let v = query.find(|&(ref k, _)| k == "v").unwrap().1;
                let v = percent_decode(v.as_bytes()).decode_utf8()?;
                client
                    .get(&format!(
                        "https://www.googleapis.com/youtube/v3/videos?part=status,snippet,\
                     contentDetails,statistics&key={}&id={}",
                        cfg.youtube_key.as_ref().unwrap(),
                        v.as_ref()
                    ))
                    .send()
            } else {
                client
                    .get(&format!(
                        "https://www.googleapis.com/youtube/v3/videos?part=status,snippet,\
                     contentDetails,statistics&key={}&id={}",
                        cfg.youtube_key.as_ref().unwrap(),
                        path.split('?').next().unwrap()
                    ))
                    .send()
            }?
            .json()?;
            let title = resp
                .pointer("/items/0/snippet/title")
                .unwrap()
                .as_str()
                .unwrap();
            let duration = resp
                .pointer("/items/0/contentDetails/duration")
                .unwrap()
                .as_str()
                .unwrap();
            Ok(format!(
                "\x02[youtube]\x02 {} | \x02Duration:\x02 {}",
                title,
                format_duration(duration)
            ))
        } else if path == "results" {
            unimplemented!()
        } else {
            unimplemented!("{}", path)
        }
    } else if module_enabled_channel(cfg, target, "imdb") && domain.ends_with("imdb.com") {
        if let Some(segments) = url.path_segments() {
            let segments: Vec<&str> = segments.collect();
            if segments.len() >= 2 && segments[0] == "title" {
                let id = segments[1];
                if id.starts_with("tt") {
                    return imdb::handle_url(cfg, id);
                }
            }
        }
        Err(Error::NoExtractableData)
    } else if module_enabled_channel(cfg, target, "mal") && domain.ends_with("myanimelist.net") {
        let res = url.path_segments().and_then(|segments| {
            let segments: Vec<&str> = segments.collect();
            if segments.len() >= 2 {
                if segments[0] == "anime" {
                    Some(mal::handle_anime_url(cfg, segments[1]))
                } else if segments[0] == "manga" {
                    Some(mal::handle_manga_url(cfg, segments[1]))
                } else {
                    None
                }
            } else {
                None
            }
        });
        if let Some(Ok(reply)) = res {
            return Ok(reply);
        }
        handle_generic(&client, &url)
    } else if module_enabled_channel(cfg, target, "mal") && domain.ends_with("anilist.co") {
        let res = url.path_segments().and_then(|segments| {
            let segments: Vec<&str> = segments.collect();
            if segments.len() >= 2 {
                if segments[0] == "anime" {
                    Some(mal::handle_anilist_url(cfg, segments[1], false))
                } else if segments[0] == "manga" {
                    Some(mal::handle_anilist_url(cfg, segments[1], true))
                } else {
                    None
                }
            } else {
                None
            }
        });
        if let Some(Ok(reply)) = res {
            return Ok(reply);
        }
        handle_generic(&client, &url)
    } else if module_enabled_channel(cfg, target, "mal")
        && (domain.ends_with("kitsu.app") || domain.ends_with("kitsu.io"))
    {
        let res = url.path_segments().and_then(|segments| {
            let segments: Vec<&str> = segments.collect();
            if segments.len() >= 2 {
                if segments[0] == "anime" {
                    Some(mal::handle_kitsu_url(cfg, segments[1], false))
                } else if segments[0] == "manga" {
                    Some(mal::handle_kitsu_url(cfg, segments[1], true))
                } else {
                    None
                }
            } else {
                None
            }
        });
        if let Some(Ok(reply)) = res {
            return Ok(reply);
        }
        handle_generic(&client, &url)
    } else if module_enabled_channel(cfg, target, "mal") && domain.ends_with("anidb.net") {
        let res = if let Some(aid) = url
            .query_pairs()
            .find(|&(ref k, _)| k == "aid")
            .map(|(_, v)| v)
        {
            Some(mal::handle_anidb_url(cfg, &aid))
        } else {
            url.path_segments().and_then(|segments| {
                let segments: Vec<&str> = segments.collect();
                if !segments.is_empty() {
                    if segments[0] == "anime" && segments.len() >= 2 {
                        Some(mal::handle_anidb_url(cfg, segments[1]))
                    } else if segments[0].starts_with('a') {
                        Some(mal::handle_anidb_url(cfg, &segments[0][1..]))
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
        };
        if let Some(Ok(reply)) = res {
            return Ok(reply);
        }
        handle_generic(&client, &url)
    } else if module_enabled_channel(cfg, target, "wolframalpha")
        && domain.ends_with("wolframalpha.com")
    {
        let i = url.query_pairs().find(|&(ref k, _)| k == "i").unwrap().1;
        let i = percent_decode(i.as_bytes()).decode_utf8()?;
        let resp = query::query(
            None,
            cfg.wolframalpha_appid.as_ref().unwrap(),
            &i,
            Some(query::QueryParameters {
                includepodid: Some("Result"),
                reinterpret: Some("true"),
                ..Default::default()
            }),
        )?;
        if let Some(pods) = resp.pods {
            Ok(format!(
                "{}{}",
                sign,
                pods[0].subpods[0].plaintext.as_ref().unwrap()
            ))
        } else {
            Err(Error::NoExtractableData)
        }
    } else if module_enabled_channel(cfg, target, "jisho") && domain.ends_with("jisho.org") {
        jisho::handle(
            percent_decode(url.path_segments().unwrap().last().unwrap().as_bytes())
                .decode_utf8()?
                .borrow(),
            sign,
        )
    } else if module_enabled_channel(cfg, target, "google") && domain.contains(".google.") {
        if url.path_segments().unwrap().last().unwrap() != "search" {
            return Err(Error::NoExtractableData);
        }
        let body: Value = client
            .get(&format!(
                "https://www.googleapis.com/customsearch/v1?num=3&fields=items\
             &cx={}&key={}&q={}",
                cfg.google_search_id.as_ref().unwrap(),
                cfg.google_search_key.as_ref().unwrap(),
                percent_decode(
                    url.query_pairs()
                        .find(|&(ref k, _)| k == "q")
                        .unwrap()
                        .1
                        .as_bytes()
                )
                .decode_utf8()?
            ))
            .header("User-Agent", USER_AGENT)
            .send()?
            .json()?;

        let shortener = UrlShortener::new()?;
        let mut formatted = String::new();
        for (n, item) in body
            .pointer("/items")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let url = item.pointer("/link").unwrap().as_str().unwrap();
            formatted.push_str(&format!(
                "\x02{}\x02: {} [{}]{}",
                n + 1,
                shortener
                    .try_generate(url, Some(&[Provider::IsGd, Provider::VGd, Provider::HmmRs]))?,
                item.pointer("/snippet")
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .replace('\n', ""),
                if n != 2 { "; " } else { "" }
            ));
        }
        Ok(formatted)
    } else if domain.ends_with("store.steampowered.com") {
        if let Some(segments) = url.path_segments() {
            let segments: Vec<&str> = segments.collect();
            if segments.len() >= 2 && segments[0] == "app" {
                let app_id = segments[1];
                if app_id.parse::<u64>().is_ok() {
                    return handle_steam(&client, app_id);
                }
            }
        }
        handle_generic(&client, &url)
    } else {
        handle_generic(&client, &url)
    }
}

fn handle_generic(client: &Client, url: &Url) -> Result<String> {
    let response = client
        .head(url.as_str())
        .header("User-Agent", USER_AGENT)
        .send()?;
    let headers = response.headers();
    let content_length = headers.get(CONTENT_LENGTH);
    let content_type = headers.get(CONTENT_TYPE);

    match (content_length, content_type) {
        (Some(l), Some(mime))
            if mime
                .to_str()
                .unwrap_or("")
                .parse::<Mime>()
                .map(|m| m.subtype() != mime::HTML)
                .unwrap_or(false) =>
        {
            Ok(format!(
                "\x02[{}]\x02 {}",
                mime.to_str().unwrap_or("unknown"),
                format_size(
                    l.to_str().unwrap_or("0").parse::<usize>().unwrap_or(0),
                    BINARY
                )
            ))
        }
        (None, Some(mime))
            if mime
                .to_str()
                .unwrap_or("")
                .parse::<Mime>()
                .map(|m| m.subtype() != mime::HTML)
                .unwrap_or(false) =>
        {
            Ok(format!("\x02[{}]\x02", mime.to_str().unwrap_or("unknown")))
        }
        (_, Some(mime))
            if mime
                .to_str()
                .unwrap_or("")
                .parse::<Mime>()
                .map(|m| m.subtype() == mime::HTML)
                .unwrap_or(false) =>
        {
            let mut response = client
                .get(url.as_str())
                .header("User-Agent", USER_AGENT)
                .send()?;
            let mut bytes = Vec::new();
            response.read_to_end(&mut bytes)?;

            let dom = body_from_charsets(bytes, headers).and_then(|body| {
                Ok(
                    html5ever::parse_document(RcDom::default(), Default::default())
                        .from_utf8()
                        .read_from(&mut Cursor::new(body))?,
                )
            })?;

            let mut title = String::new();
            let mut description = String::new();
            walk_for_metadata(&dom.document, &mut title, &mut description);
            let title = title.trim();
            let _description = description.trim();
            if title.is_empty() {
                Err(Error::NoExtractableData)
            } else {
                Ok(format!("\x02[title]\x02 {}", title))
            }
        }
        _ => Err(Error::NoExtractableData),
    }
}

fn format_duration(duration: &str) -> String {
    let s = duration.trim_start_matches("PT");
    let mut hours = 0;
    let mut minutes = 0;
    let mut seconds = 0;
    let mut current_num = String::new();

    for c in s.chars() {
        if c.is_numeric() {
            current_num.push(c);
        } else {
            let val = current_num.parse::<u64>().unwrap_or(0);
            current_num.clear();
            match c {
                'H' => hours = val,
                'M' => minutes = val,
                'S' => seconds = val,
                _ => {}
            }
        }
    }

    let total_minutes = hours * 60 + minutes;
    let mut parts = Vec::new();
    if total_minutes > 0 {
        parts.push(format!("{} minutes", total_minutes));
    }
    if seconds > 0 {
        parts.push(format!("{} seconds", seconds));
    }

    if parts.is_empty() {
        "0 seconds".to_string()
    } else {
        parts.join(", ")
    }
}

fn handle_steam(client: &Client, app_id: &str) -> Result<String> {
    let resp: Value = client
        .get(&format!(
            "https://store.steampowered.com/api/appdetails?appids={}",
            app_id
        ))
        .header("User-Agent", USER_AGENT)
        .send()?
        .json()?;

    let app_data = resp
        .pointer(&format!("/{}", app_id))
        .and_then(|v| v.pointer("/data"))
        .ok_or(Error::NoExtractableData)?;

    let title = app_data
        .pointer("/name")
        .and_then(|v| v.as_str())
        .ok_or(Error::NoExtractableData)?;

    let mut platforms = Vec::new();
    if app_data
        .pointer("/platforms/windows")
        .and_then(|v| v.as_bool())
        == Some(true)
    {
        platforms.push("Windows");
    }
    if app_data.pointer("/platforms/mac").and_then(|v| v.as_bool()) == Some(true) {
        platforms.push("macOS");
    }
    if app_data
        .pointer("/platforms/linux")
        .and_then(|v| v.as_bool())
        == Some(true)
    {
        platforms.push("Linux");
    }

    let platform_str = if platforms.is_empty() {
        "Unknown".to_string()
    } else {
        platforms.join(", ")
    };

    let genres: Vec<String> = app_data
        .pointer("/genres")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|g| {
                    g.pointer("/description")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                })
                .collect()
        })
        .unwrap_or_default();

    let genres_str = if genres.is_empty() {
        "Unknown".to_string()
    } else {
        genres.join(", ")
    };

    Ok(format!(
        "[steam] {} | {} | {}",
        title, platform_str, genres_str
    ))
}

fn _pretty_number(num: &str) -> String {
    let len = num.chars().count();
    let mut ret = String::with_capacity(len + len / 3);
    for (n, e) in num.chars().rev().enumerate() {
        ret.insert(0, e);
        if (n + 1) % 3 == 0 && n != 0 && n + 1 != len {
            ret.insert(0, ',');
        }
    }
    ret
}

fn body_from_charsets(bytes: Vec<u8>, headers: &HeaderMap) -> Result<String> {
    if let Some(ct) = headers.get(CONTENT_TYPE) {
        let mime = ct.to_str().unwrap_or("").parse::<Mime>();
        match mime.as_ref().ok().and_then(|m| m.get_param(mime::CHARSET)) {
            None => Ok(ISO_8859_1.decode(&bytes, DecoderTrap::Replace).unwrap()),
            Some(mime::UTF_8) => Ok(String::from_utf8(bytes)?),
            Some(charset) => Ok(encoding_from_whatwg_label(charset.as_ref())
                .unwrap_or(ISO_8859_1)
                .decode(&bytes, DecoderTrap::Replace)
                .unwrap()),
        }
    } else {
        Ok(String::from_utf8(bytes)?)
    }
}

fn walk_for_metadata(node: &Handle, title: &mut String, description: &mut String) {
    match node.data {
        NodeData::Element {
            ref name,
            ref attrs,
            ..
        } => {
            if &*name.local == "title" && title.is_empty() {
                for child in node.children.borrow().iter() {
                    if let NodeData::Text { ref contents } = child.data {
                        let text = contents.borrow();
                        let text = text.trim();
                        if text != "" && text != "\n" {
                            title.push_str(text);
                        }
                    }
                }
            } else if cfg!(feature = "show_description") && &*name.local == "meta" {
                let mut in_description = false;
                for attr in attrs.borrow().iter() {
                    if &*attr.name.local == "name" && &*attr.value == "description" {
                        in_description = true;
                    } else if &*attr.name.local == "content" && in_description {
                        in_description = false;
                        description.push_str(attr.value.trim());
                    }
                }
            }
        }
        NodeData::ProcessingInstruction { .. } => unreachable!(),
        NodeData::Document { .. }
        | NodeData::Doctype { .. }
        | NodeData::Comment { .. }
        | NodeData::Text { .. } => {}
    }
    for child in node.children.borrow().iter() {
        walk_for_metadata(child, title, description);
    }
}

mod jisho {
    use percent_encoding::percent_decode;
    use reqwest::blocking::Client;

    use crate::errors::*;

    const API_BASE: &str = "http://jisho.org/api/v1/search/words?keyword=";

    #[derive(Clone, Debug, PartialEq, Deserialize)]
    pub struct ApiResponse {
        pub meta: Meta,
        pub data: Vec<DataPoint>,
    }

    #[derive(Clone, Debug, PartialEq, Deserialize)]
    pub struct Meta {
        pub status: usize,
    }

    #[derive(Clone, Debug, PartialEq, Deserialize)]
    pub struct DataPoint {
        pub is_common: Option<bool>,
        pub tags: Vec<String>,
        pub japanese: Vec<Japanese>,
        pub senses: Vec<Senses>,
    }

    #[derive(Clone, Debug, PartialEq, Deserialize)]
    pub struct Japanese {
        pub word: Option<String>,
        pub reading: Option<String>,
    }

    #[derive(Clone, Debug, PartialEq, Deserialize)]
    pub struct Senses {
        pub english_definitions: Vec<String>,
        pub parts_of_speech: Vec<String>,
    }

    pub fn handle(input: &str, sign: &str) -> Result<String> {
        let client = Client::builder()
            .local_address("0.0.0.0".parse::<std::net::IpAddr>().unwrap())
            .build()?;
        let resp: ApiResponse = client
            .get(&(API_BASE.to_owned() + &percent_decode(input.as_bytes()).decode_utf8()?))
            .send()?
            .json()?;
        let resp = resp.data;

        let mut ret = String::from(sign);

        for (n, dp) in resp.iter().take(3).enumerate() {
            if n == 0 {
                ret.push_str("\x021\x02: ");
            } else {
                ret.push_str(&format!("; \x02{}\x02: ", n + 1));
            }
            let mut senses = String::new();
            for (n, s) in dp.senses.iter().take(3).enumerate() {
                let mut parts_of_speech = String::new();
                for (n, p) in s.parts_of_speech.iter().enumerate() {
                    if n == 0 {
                        parts_of_speech.push_str(p);
                    } else {
                        parts_of_speech.push_str(&format!(", {}", p));
                    }
                }
                if n == 0 {
                    senses.push_str(&format!(
                        "{}: {}",
                        &parts_of_speech, &s.english_definitions[0]
                    ));
                } else {
                    senses.push_str(&format!(", {}", &s.english_definitions[0]));
                }
            }
            if let Some(w) = dp.japanese[0].word.as_ref() {
                ret.push_str(w);
                if let Some(r) = dp.japanese[0].reading.as_ref() {
                    ret.push_str(&format!("({})", r));
                }
            } else if let Some(r) = dp.japanese[0].reading.as_ref() {
                ret.push_str(r);
            }

            ret.push_str(&format!(
                " {}{} [{}]",
                if let Some(c) = dp.is_common {
                    if c {
                        "Common"
                    } else {
                        "Uncommon"
                    }
                } else {
                    ""
                },
                if dp.tags.is_empty() {
                    "".into()
                } else {
                    let mut out = String::from("(");
                    for (n, t) in dp.tags.iter().enumerate() {
                        if n == 0 {
                            out.push_str(t);
                        } else {
                            out.push_str(&format!(", {}", t));
                        }
                    }
                    out.push_str(")");
                    out
                },
                &senses,
            ));
        }
        if ret != sign {
            Ok(ret)
        } else {
            Err(Error::NoExtractableData)
        }
    }
}

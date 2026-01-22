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

use serpapi::serpapi::Client;
use std::collections::HashMap;
use tokio::runtime::Runtime;

use crate::config::ServerCfg;
use crate::errors::*;

pub fn handle(cfg: &ServerCfg, msg: &str, _target: &str, sender: &str) -> Result<String> {
    let rt = Runtime::new().map_err(|e| Error::from(format!("Failed to create runtime: {}", e)))?;

    let api_key = cfg
        .serpapi_key
        .as_ref()
        .ok_or_else(|| Error::from("SerpApi key not configured".to_string()))?;

    let mut params = HashMap::new();
    params.insert("engine".to_string(), "duckduckgo".to_string());
    params.insert("api_key".to_string(), api_key.clone());
    params.insert("kl".to_string(), "us-en".to_string());
    params.insert("q".to_string(), msg.to_string());

    let client =
        Client::new(params).map_err(|e| Error::from(format!("Failed to create client: {}", e)))?;

    let res = rt.block_on(client.search(HashMap::new()));

    match res {
        Ok(results) => {
            let organic_results = results.get("organic_results").and_then(|v| v.as_array());

            if let Some(items) = organic_results {
                if items.is_empty() {
                    return Ok("No results found.".to_string());
                }

                let mut ret = format!("{}: ", sender);
                let formatted_items: Vec<String> = items
                    .iter()
                    .take(4)
                    .filter_map(|item| {
                        let title = item.get("title")?.as_str()?;
                        let link = item.get("link")?.as_str()?;
                        Some(format!("\x02{}\x02 - <{}>", title, link))
                    })
                    .collect();

                if formatted_items.is_empty() {
                    return Ok("No results found.".to_string());
                }

                ret.push_str(&formatted_items.join(", "));
                Ok(ret)
            } else {
                Ok("No results found.".to_string())
            }
        }
        Err(e) => Err(Error::from(format!("SerpApi error: {}", e))),
    }
}

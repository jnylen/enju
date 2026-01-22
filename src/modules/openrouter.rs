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
use serde::{Deserialize, Serialize};

use crate::config::ServerCfg;
use crate::errors::*;

#[derive(Serialize, Debug)]
struct OpenRouterRequest {
    model: String,
    messages: Vec<Message>,
    max_tokens: Option<u32>,
}

#[derive(Serialize, Debug)]
struct Message {
    role: String,
    content: String,
}

#[derive(Deserialize, Debug)]
struct OpenRouterResponse {
    choices: Vec<Choice>,
}

#[derive(Deserialize, Debug)]
struct Choice {
    message: ResponseMessage,
}

#[derive(Deserialize, Debug)]
struct ResponseMessage {
    content: String,
}

pub fn handle(cfg: &ServerCfg, question: &str, nick: &str) -> Result<String> {
    let api_key = cfg
        .openrouter_api_key
        .as_ref()
        .ok_or_else(|| Error::from("OpenRouter API key not configured".to_string()))?;

    let model = cfg
        .openrouter_model
        .as_ref()
        .ok_or_else(|| Error::from("OpenRouter model not configured".to_string()))?;

    let client = Client::new();

    let request = OpenRouterRequest {
        model: model.clone(),
        messages: vec![
            Message {
                role: "system".to_string(),
                content: "You are a helpful IRC bot. Give brief answers. **Bold** only for emphasis. Plain text only - no markdown formatting whatsoever: no *italic*, no `code blocks`, no inline code, no links, no ~~strikethrough~~, no >quotes, no #headers, no - or * lists, no --- separators, no tables, no images. Single line only. Keep under 200 characters.".to_string(),
            },
            Message {
                role: "user".to_string(),
                content: question.to_string(),
            }
        ],
        max_tokens: Some(50), // Leave room for truncation and response formatting
    };

    let response = client
        .post("https://openrouter.ai/api/v1/chat/completions")
        .header("Authorization", format!("Bearer {}", api_key))
        .header("Content-Type", "application/json")
        .json(&request)
        .send()?;

    if !response.status().is_success() {
        return Err(Error::from(format!(
            "OpenRouter API error: {}",
            response.status()
        )));
    }

    let openrouter_response: OpenRouterResponse = response.json()?;

    let content = openrouter_response
        .choices
        .first()
        .and_then(|choice| Some(choice.message.content.clone()))
        .ok_or_else(|| Error::from("No response from OpenRouter".to_string()))?;

    // Convert markdown bold to IRC bold formatting
    let irc_formatted = content.replace("**", "\x02");

    Ok(format!("{}: {}", nick, irc_formatted))
}

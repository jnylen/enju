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

use irc::client::data::config::Config as IrcConfig;
use toml::de;

use std::collections::HashMap;

use crate::errors::*;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(rename = "server")]
    pub servers: Vec<ServerCfg>,
    #[serde(default = "default_command_modifier")]
    pub command_modifier: String,
    #[serde(default = "default_command_modifier2")]
    pub command_modifier2: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerCfg {
    pub address: String,
    pub port: u16,
    pub nickname: String,
    #[serde(rename = "alternative_nicknames")]
    pub alt_nicknames: Option<Vec<String>>,
    #[serde(rename = "nickserv_password")]
    pub nick_password: String,
    pub server_password: Option<String>,
    pub database: String,
    #[serde(rename = "weather_api_key")]
    pub weather_secret: Option<String>,
    pub wolframalpha_appid: Option<String>,
    #[serde(rename = "youtube_api_key")]
    pub youtube_key: Option<String>,
    #[serde(rename = "omdb_api_key")]
    pub omdb_key: Option<String>,
    #[serde(rename = "serpapi_api_key")]
    pub serpapi_key: Option<String>,
    pub google_search_id: Option<String>,
    pub google_search_key: Option<String>,
    pub ids_moe_api_key: Option<String>,
    #[serde(rename = "openrouter_api_key")]
    pub openrouter_api_key: Option<String>,
    #[serde(rename = "openrouter_model")]
    pub openrouter_model: Option<String>,
    pub max_burst_messages: Option<u32>,
    pub burst_window_length: Option<u32>,
    #[serde(rename = "owners")]
    pub owners: Vec<String>,
    pub wormy_nick: Option<String>,
    #[serde(rename = "channel")]
    pub channels: Vec<ChannelCfg>,
    pub use_ssl: bool,
    #[serde(default = "default_verify_cert")]
    pub verify_cert: bool,
    #[serde(rename = "web_server")]
    pub web_server: Option<WebServerCfg>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebServerCfg {
    pub enabled: bool,
    pub bind_address: String, // e.g., "127.0.0.1:8080"
    pub channel: String,      // Channel to display bans for
    #[serde(default = "default_web_username")]
    pub username: String, // Basic auth username
    #[serde(default = "default_web_password")]
    pub password: String, // Basic auth password
}

fn default_web_username() -> String {
    String::new()
}

fn default_web_password() -> String {
    String::new()
}

fn default_verify_cert() -> bool {
    true
}

fn default_command_modifier() -> String {
    ".".to_string()
}

fn default_command_modifier2() -> String {
    "?".to_string()
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelCfg {
    pub name: String,
    pub password: Option<String>,
    pub url_blacklisted_domains: Option<Vec<String>>,
    pub modules: Vec<String>,
    #[allow(dead_code)] // Read from TOML config, used when protection is enabled
    pub protection: Option<ProtectionConfig>,
    pub log_channel: Option<String>, // Optional log channel for ban/kick/protection notifications
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct ProtectionConfig {
    pub flood: Option<FloodProtection>,
    pub low_flood: Option<LowFloodProtection>,
    pub repeat: Option<RepeatProtection>,
    pub mass_repeat: Option<MassRepeatProtection>,
    pub capslock: Option<CapslockProtection>,
    pub hilight: Option<HilightProtection>,
    pub ctcp: Option<CtcpProtection>,
    pub notice: Option<NoticeProtection>,
    pub cycle: Option<CycleProtection>,
    pub massjoin: Option<MassjoinProtection>,
    pub nick_flood: Option<NickFloodProtection>,
    pub clone: Option<CloneProtection>,
    pub bad_user: Option<BadUserProtection>,
    pub attack: Option<AttackProtection>,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct FloodProtection {
    pub messages: u32,    // Number of messages
    pub seconds: u32,     // In this many seconds
    pub action: String,   // "ban", "quiet", "kick"
    pub duration: String, // Ban duration like "1h"
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct LowFloodProtection {
    pub messages: u32, // Number of messages
    pub seconds: u32,  // In this many seconds
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct RepeatProtection {
    pub messages: u32, // Number of similar messages
    pub seconds: u32,  // In this many seconds
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct MassRepeatProtection {
    pub users: u32,    // Number of users
    pub messages: u32, // Sending similar messages
    pub seconds: u32,  // In this many seconds
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct CapslockProtection {
    pub percent: u32,    // Percentage of UPPERCASE
    pub min_length: u32, // Minimum message length
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct HilightProtection {
    pub nicks: u32, // Number of nicks mentioned
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct CtcpProtection {
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct NoticeProtection {
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct CycleProtection {
    pub cycles: u32,  // Number of join/parts
    pub seconds: u32, // In this many seconds
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct MassjoinProtection {
    pub users: u32,   // Number of users from same host
    pub seconds: u32, // In this many seconds
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct NickFloodProtection {
    pub changes: u32, // Number of nick changes
    pub seconds: u32, // In this many seconds
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct CloneProtection {
    pub clones: u32, // Number of connections from same host
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct BadUserProtection {
    pub infractions: u32, // Number of protection triggers
    pub seconds: u32,     // In this many seconds
    pub action: String,
    pub duration: String,
}

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // Fields read from TOML config at runtime
pub struct AttackProtection {
    pub users: u32,     // Number of users triggering protections
    pub seconds: u32,   // In this many seconds
    pub action: String, // "mode +i", "mode +r", etc.
}

impl ServerCfg {
    pub fn gen_irc_config(&self) -> IrcConfig {
        IrcConfig {
            nickname: Some(self.nickname.clone()),
            alt_nicks: self.alt_nicknames.clone().unwrap_or_default(),
            nick_password: Some(self.nick_password.clone()),
            server: Some(self.address.clone()),
            port: Some(self.port),
            password: self.server_password.clone(),
            use_tls: Some(self.use_ssl),
            channels: self.channels.iter().map(|c| c.name.clone()).collect(),
            channel_keys: {
                if self.channels.iter().all(|c| c.password.is_none()) {
                    HashMap::new()
                } else {
                    let mut hm = HashMap::with_capacity(self.channels.len());
                    for c in &self.channels {
                        if let Some(ref key) = c.password {
                            hm.insert(c.name.clone(), key.clone());
                        }
                    }
                    hm.shrink_to_fit();
                    hm
                }
            },
            max_messages_in_burst: self.max_burst_messages.or(Some(10)),
            burst_window_length: self.burst_window_length.or(Some(1)),
            encoding: Some("UTF-8".to_owned()),
            should_ghost: true,
            options: {
                let mut map = HashMap::new();
                if !self.verify_cert {
                    map.insert("verify_ssl".to_owned(), "false".to_owned());
                }
                map
            },
            version: Some(format!("Packet {}", env!("CARGO_PKG_VERSION"))),
            source: Some("https://github.com/jnylen/packet".into()),
            ..Default::default()
        }
    }
}

pub fn parse_config(input: &str) -> Result<Config> {
    let ret = de::from_str::<Config>(input)?;
    for srv in &ret.servers {
        if srv.weather_secret.is_none()
            && srv
                .channels
                .iter()
                .any(|c| c.modules.iter().any(|m| m == "weather"))
        {
            panic!(
                "Weather module enabled on {:?}, but no weather API key given",
                &srv.address
            );
        } else if srv.wolframalpha_appid.is_none()
            && srv
                .channels
                .iter()
                .any(|c| c.modules.iter().any(|m| m == "wolframaplha"))
        {
            panic!(
                "Wolframalpha module enabled on {:?}, but no appid given",
                &srv.address
            );
        } else if srv.youtube_key.is_none()
            && srv
                .channels
                .iter()
                .any(|c| c.modules.iter().any(|m| m == "youtube"))
        {
            panic!(
                "Youtube module enabled on {:?}, but no key given",
                &srv.address
            );
        } else if srv.wormy_nick.is_none()
            && srv
                .channels
                .iter()
                .any(|c| c.modules.iter().any(|m| m == "wormy"))
        {
            panic!(
                "Wormy module enabled on {:?}, but no nick given",
                &srv.address
            );
        } else if (srv.google_search_id.is_none() || srv.google_search_key.is_none())
            && srv
                .channels
                .iter()
                .any(|c| c.modules.iter().any(|m| m == "google"))
        {
            panic!(
                "Google module enabled on {:?}, but no search id given",
                &srv.address
            );
        } else if srv.openrouter_api_key.is_none()
            && srv
                .channels
                .iter()
                .any(|c| c.modules.iter().any(|m| m == "openrouter"))
        {
            panic!(
                "OpenRouter module enabled on {:?}, but no API key given",
                &srv.address
            );
        }
    }
    Ok(ret)
}

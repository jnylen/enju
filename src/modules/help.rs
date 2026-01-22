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

use crate::config::ServerCfg;

pub fn handle(
    cfg: &ServerCfg,
    target: &str,
    msg: &str,
    private: bool,
    nick: &str,
) -> Option<String> {
    let is_owner = cfg.owners.iter().any(|o| o == nick);
    if &msg[1..] == "help" {
        if private {
            let mut modules =
                "duckduckgo, url-info, weather, time, tell, seen, aotw, motw, hotw, quote, np"
                    .to_owned();
            if is_owner {
                modules.push_str(", admin");
            }
            Some(format!(
                "Hi! For more information, use .help <module>. You can use these modules: `{}`.",
                modules
            ))
        } else {
            let mut modules = cfg
                .channels
                .iter()
                .find(|c| &*c.name == target)
                .unwrap()
                .modules
                .clone();
            modules.sort();
            Some(format!(
                "For more information, use .help <module>. \
                 Enabled modules: {:?}",
                &modules
            ))
        }
    } else {
        // Starts with help, e.g. more args
        match msg[6..].trim() {
            "ddg" | ".ddg" => {
                Some(".ddg <search> uses ddg's instant answer API to perform a search.".to_owned())
            }
            "tell" | ".tell" => Some(
                ".tell <nick> <message> will tell the user with <nick> <message>, \
                 when they join a channel shared with me."
                    .to_owned(),
            ),
            "weather" | ".weather" => Some(
                "`.weather [<n|x-y><d|h>] [location]` will show weather information \
                 powered by WeatherAPI. If you specify `n` and `d` xor `h`, data of the next \
                 `n`th`d|h` will be replied with. Specifying a range of `x-y` will use data of \
                 that range. Data is available for the next 168h, or 7d. If you omit `location`, \
                 the location you last used will be used."
                    .to_owned(),
            ),
            "url-info" | "url" => Some(
                "url-info fetches urls posted in the channel and displays their metadata, \
                 and, depending on the website, more. Current additional metadata: wolframalpha\
                 , jisho, youtube."
                    .to_owned(),
            ),
            "who" | ".who" => Some(
                "If enju runs as part of a wormy hivemind(e.g. sees messages from other \
                 bots as his own nick), this will inform the user whether enju answered the \
                 last command."
                    .to_owned(),
            ),
            "choose" | ".choose" => Some(
                ".choose x y\\ x \"z\" 'r' … will randomly pick one of the provided elements, \
                 which are parsed via shlex."
                    .to_owned(),
            ),
            "8ball" | ".8ball" => Some(
                ".8ball <question> will give you a random answer from the Magic 8 Ball."
                    .to_owned(),
            ),
            "imdb" | ".imdb" => Some(
                ".imdb <query> searches for a movie or series on IMDB.".to_owned()
            ),
            "anime" | ".anime" => Some(
                ".anime <query> searches for an anime on MyAnimeList.".to_owned()
            ),
            "manga" | ".manga" => Some(
                ".manga <query> searches for a manga on MyAnimeList.".to_owned()
            ),
            "seen" | ".seen" => Some(
                ".seen <nick> will tell you when the user with <nick> was last seen.".to_owned()
            ),
            "time" | ".time" => Some(
                ".time [location] will show the current time for the specified location. \
                 If you omit `location`, the location you last used will be used."
                    .to_owned()
            ),
            "aotw" | ".aotw" => Some(
                ".aotw <text> sets your Anime of the Week. .aotw shows the current one. \
                 Rotates every Monday 00:00 UTC. Owners can manually rotate with .rotate aotw."
                    .to_owned()
            ),
            "motw" | ".motw" => Some(
                ".motw <text> sets your Manga of the Week. .motw shows the current one. \
                 Rotates every Monday 00:00 UTC. Owners can manually rotate with .rotate motw."
                    .to_owned()
            ),
            "hotw" | ".hotw" => Some(
                ".hotw <text> sets your Hentai of the Week. .hotw shows the current one. \
                 Rotates every Monday 00:00 UTC. Owners can manually rotate with .rotate hotw."
                    .to_owned()
            ),
            "quote" | ".quote" => Some(
                ".addquote <nick> <quote> records a quote. .delquote <nick> <number> removes it. \
                 .quote <nick> [number] displays a quote. Quotes are per channel."
                     .to_owned()
            ),
            "np" | ".np" => Some(
                "`.np [listenbrainz_username]` will show what you are currently playing on ListenBrainz. \
                 If you specify a ListenBrainz username, it will be saved for future use. \
                 If you omit the username, it will use the username you last specified."
                     .to_owned()
            ),
            "chantracker" => Some(
                "ChanTracker provides comprehensive IRC channel management. Available commands: \
                 .admin (manage permissions), .b/.q/.e/.i (ban/quiet/exempt/invite), \
                 .ub/.uq/.ue/.ui (unban/unquiet/etc), .info/.detail/.affect (query bans), \
                 .query/.pending/.check (search), .summary (statistics), .edit/.mark (modify), \
                 ?op/?deop (op/deop users), ?k (kick), ?mode (channel modes - ops/owners only). \
                 Use `.help <command>` for specific command help."
                    .to_owned()
            ),
            "join" | ".join" if is_owner => Some(
                ".join <channel> [key] will make the bot join the specified channel."
                    .to_owned()
            ),
            "part" | ".part" if is_owner => Some(
                ".part [channel] [reason] will make the bot part the specified channel (or the current one)."
                    .to_owned()
            ),
            "exit" | ".exit" | "quit" | ".quit" if is_owner => Some(
                "Exits the bot process."
                    .to_owned()
            ),
            "admin" if is_owner => Some(
                "Admin commands: .join, .part, .exit, .quit, .rotate <aotw|motw|hotw>."
                    .to_owned()
            ),
            _ => if super::module_enabled_channel(cfg, &*target, "wormy") {
                None
            } else {
                Some("Unknown or undocumented module, sorry.".into())
            },
        }
    }
}

pub fn list_commands(cfg: &ServerCfg, target: &str, private: bool, nick: &str) -> String {
    let mut commands = vec![".ping", ".help", ".list"];
    let is_owner = cfg.owners.iter().any(|o| o == nick);

    if is_owner {
        commands.extend_from_slice(&[".join", ".part", ".exit", ".quit"]);
    }

    if private {
        commands.extend_from_slice(&[
            ".ddg",
            ".g",
            "?ddg",
            "?g",
            ".weather",
            ".tell",
            ".seen",
            ".c",
            ".wa",
            ".choose",
            ".8ball",
            ".jisho",
            ".imdb",
            ".anime",
            ".manga",
            ".addquote",
            ".delquote",
            ".quote",
            ".np",
        ]);
    } else {
        if let Some(channel) = cfg.channels.iter().find(|c| &*c.name == target) {
            for module in &channel.modules {
                commands.extend(get_commands_for_module(module));
            }
        }
    }

    commands.sort();
    commands.dedup();

    format!("Available commands: {}", commands.join(", "))
}

fn get_commands_for_module(module: &str) -> Vec<&'static str> {
    match module {
        "duckduckgo" => vec![".ddg", ".g", "?ddg", "?g"],
        "currency" => vec![".c"],
        "tell" => vec![".tell"],
        "seen" => vec![".seen"],
        "weather" => vec![".weather"],
        "wolframalpha" => vec![".wa"],
        "choose" => vec![".choose"],
        "eightball" => vec![".8ball"],
        "jisho" => vec![".jisho"],
        "imdb" => vec![".imdb"],
        "mal" => vec![".anime", ".manga"],
        "wormy" => vec![".who"],
        "aotw" => vec![".aotw", ".rotate aotw"],
        "quote" => vec![".addquote", ".delquote", ".quote"],
        "np" => vec![".np"],
        "chantracker" => vec![
            ".admin", ".b", ".ub", ".q", ".uq", ".e", ".ue", ".i", ".ui", ".info", ".detail",
            ".affect", ".query", ".pending", ".check", ".summary", ".edit", ".mark", "?op",
            "?deop", "?k", "?mode",
        ],
        _ => vec![],
    }
}

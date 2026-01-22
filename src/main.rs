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
#![recursion_limit = "128"]

extern crate chrono;
extern crate chrono_tz;
extern crate crossbeam;
extern crate duckduckgo_rs;
extern crate encoding;
extern crate html5ever;
extern crate humansize;
extern crate irc;
extern crate mime;
extern crate parking_lot;
extern crate percent_encoding;
extern crate rand;
extern crate rayon;
extern crate regex;
extern crate reqwest;
extern crate reqwest_010;
extern crate reqwest_011;
extern crate reqwest_09;
extern crate serde_json;
extern crate shlex;
extern crate slog_async;
extern crate slog_term;
extern crate threadpool;
extern crate tokio;
extern crate toml;
extern crate unicode_segmentation;
extern crate url;
extern crate urlshortener;
extern crate wolfram_alpha;

#[macro_use]
extern crate diesel;
#[macro_use]
extern crate lazy_static;
#[macro_use]
extern crate serde_derive;
#[macro_use]
extern crate slog;

use futures::stream::StreamExt;
use irc::client::prelude::*;
use slog::{Drain, Logger};
use threadpool::ThreadPool;

use std::env;
use std::fs::File;
use std::io::Read;
use std::sync::Arc;

use errors::*;

mod config;
pub mod models;
mod modules;
pub mod schema;
mod webserver;

mod errors {
    pub type Result<T> = ::std::result::Result<T, Error>;

    #[derive(Debug)]
    #[allow(dead_code)]
    pub enum Error {
        NoExtractableData,

        Toml(::toml::de::Error),
        Diesel(::diesel::result::Error),
        DieselConn(::diesel::result::ConnectionError),
        Reqwest(::reqwest::Error),
        Reqwest011(::reqwest_011::Error),
        Reqwest010(::reqwest_010::Error),
        Reqwest09(::reqwest_09::Error),
        Io(::std::io::Error),
        Irc(::irc::error::Error),
        Utf8String(::std::string::FromUtf8Error),
        Utf8Str(::std::str::Utf8Error),
        // Ddg(::ddg::query::Error),
        WolframAlpha(::wolfram_alpha::Error),
        UrlParse(::url::ParseError),
        String(String),
    }

    impl From<String> for Error {
        #[inline]
        fn from(e: String) -> Error {
            Error::String(e)
        }
    }

    impl From<diesel::result::Error> for Error {
        #[inline]
        fn from(e: diesel::result::Error) -> Error {
            Error::Diesel(e)
        }
    }

    impl From<diesel::ConnectionError> for Error {
        #[inline]
        fn from(e: diesel::ConnectionError) -> Error {
            Error::DieselConn(e)
        }
    }

    impl From<std::io::Error> for Error {
        #[inline]
        fn from(e: std::io::Error) -> Error {
            Error::Io(e)
        }
    }

    impl From<std::string::FromUtf8Error> for Error {
        #[inline]
        fn from(e: std::string::FromUtf8Error) -> Error {
            Error::Utf8String(e)
        }
    }

    impl From<std::str::Utf8Error> for Error {
        #[inline]
        fn from(e: std::str::Utf8Error) -> Error {
            Error::Utf8Str(e)
        }
    }

    impl From<irc::error::Error> for Error {
        #[inline]
        fn from(e: irc::error::Error) -> Error {
            Error::Irc(e)
        }
    }

    impl From<toml::de::Error> for Error {
        #[inline]
        fn from(e: toml::de::Error) -> Error {
            Error::Toml(e)
        }
    }

    impl From<::reqwest::Error> for Error {
        #[inline]
        fn from(e: ::reqwest::Error) -> Error {
            Error::Reqwest(e)
        }
    }
    impl From<::reqwest_011::Error> for Error {
        #[inline]
        fn from(e: ::reqwest_011::Error) -> Error {
            Error::Reqwest011(e)
        }
    }
    impl From<::reqwest_010::Error> for Error {
        #[inline]
        fn from(e: ::reqwest_010::Error) -> Error {
            Error::Reqwest010(e)
        }
    }
    impl From<::reqwest_09::Error> for Error {
        #[inline]
        fn from(e: ::reqwest_09::Error) -> Error {
            Error::Reqwest09(e)
        }
    }
    /* impl From<::ddg::query::Error> for Error {
        #[inline]
        fn from(e: ::ddg::query::Error) -> Error {
            Error::Ddg(e)
        }
    } */

    impl From<::wolfram_alpha::Error> for Error {
        #[inline]
        fn from(e: ::wolfram_alpha::Error) -> Error {
            Error::WolframAlpha(e)
        }
    }

    impl From<::url::ParseError> for Error {
        #[inline]
        fn from(e: ::url::ParseError) -> Error {
            Error::UrlParse(e)
        }
    }
}

// Init logging
lazy_static! {
    static ref SLOG_ROOT: Logger = {
        let decorator = slog_term::TermDecorator::new().build();
        let drain = slog_term::CompactFormat::new(decorator).build().fuse();
        let drain = slog_async::Async::new(drain).build().fuse();

        Logger::root(drain, o!("version" => env!("CARGO_PKG_VERSION")))
    };
}

// Allows slog-async to print log msgs, when errored in main, before panic
fn wait_err<T, I: Into<Error>>(res: ::std::result::Result<T, I>) -> T {
    match res {
        Ok(v) => v,
        Err(e) => {
            crit!(SLOG_ROOT, "{:?}", e.into());
            ::std::thread::sleep(::std::time::Duration::from_millis(250));
            panic!("")
        }
    }
}

#[tokio::main]
async fn main() {
    // Read and parse config file
    let mut cfg = String::new();
    wait_err(
        wait_err(File::open(
            env::args().nth(1).expect("No config file given"),
        ))
        .read_to_string(&mut cfg),
    );

    let config = wait_err(config::parse_config(&cfg));

    // Spawn two threads per channel, incase modules lag on e.g. IO
    // TODO: Needs testing if this scales/is even necessary
    let threads = config.servers.iter().fold(0, |acc, srv| {
        srv.channels.iter().fold(acc, |acc, _| acc + 2)
    });
    let pool = ThreadPool::new(threads);
    info!(
        SLOG_ROOT,
        "Created threadpool for {} threads in {} channels",
        threads,
        threads / 2
    );

    // Init modules
    wait_err(modules::init(&config, &SLOG_ROOT));

    // Extract command modifiers for use in closures
    let command_modifier = config.command_modifier.chars().next().unwrap_or('.');
    let command_modifier2 = config.command_modifier2.chars().next().unwrap_or('?');

    // Init state of each server
    let mut state = Vec::with_capacity(config.servers.len());
    for cfg in config.servers {
        let log = Arc::new(SLOG_ROOT.new(o!(
                            "Server" => format!("{} on {}:{}", cfg.nickname, cfg.address, cfg.port),
                            "Channels" => format!("{:?}", cfg.channels))));
        let client = wait_err(Client::from_config(cfg.gen_irc_config()).await);

        // Request IRCv3 capabilities for extended-join (account info on JOIN) and account-notify (login/logout notifications)
        use irc::proto::Capability;
        let _ = client.send_cap_req(&[Capability::ExtendedJoin, Capability::AccountNotify]);

        let sender = client.sender();
        state.push((client, sender, Arc::new(cfg), log));
    }

    let mut handles = Vec::new();
    for (mut srv, sender, cfg, log) in state {
        // TODO: Is there a way to do less cloning?
        let pool = pool.clone();
        let cfg = cfg.clone();
        let sender = sender.clone();
        let log = log.clone();

        modules::spawn_tasks(cfg.clone(), sender.clone(), (*log).clone());
        webserver::spawn_webserver(cfg.clone(), (*log).clone());

        let cmd_mod = command_modifier;
        let cmd_mod2 = command_modifier2;
        handles.push(tokio::spawn(async move {
            // Handle registration etc
            wait_err(srv.identify());
            wait_err(srv.send_mode(&cfg.nickname, &[Mode::Plus(UserMode::Invisible, None)]));
            // Listen for, and handle, messages
            let mut stream = wait_err(srv.stream());
            while let Some(msg) = stream.next().await {
                let msg = match msg {
                    Ok(m) => m,
                    Err(e) => {
                        crit!(&*log, "Error in stream: {:?}", e);
                        continue;
                    }
                };
                let cfg = cfg.clone();
                let sender = sender.clone();
                let log = log.clone();
                let cmd_mod_inner = cmd_mod;
                let cmd_mod2_inner = cmd_mod2;
                pool.execute(move || {
                    if let Err(e) =
                        modules::handle(&cfg, &sender, &log, &msg, cmd_mod_inner, cmd_mod2_inner)
                    {
                        crit!(&*log, "{:?}", e);
                    }
                });
            }
        }));
    }
    futures::future::join_all(handles).await;
}

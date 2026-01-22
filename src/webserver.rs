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
use crate::models;
use crate::modules;
use crate::schema;
use base64::prelude::*;
use chrono::Utc;
use diesel::prelude::*;
use slog::Logger;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use warp::http::StatusCode;
use warp::{Filter, Rejection, Reply};

/// Helper function to get the first comment (reason) for a ban
fn get_ban_reason(cfg: &ServerCfg, ban_id: i32) -> String {
    use schema::ban_comments::dsl;

    let comments: Vec<String> = modules::with_database(cfg, |db| {
        Ok(dsl::ban_comments
            .filter(dsl::ban_id.eq(ban_id))
            .order_by(dsl::id.asc())
            .select(dsl::comment)
            .load::<String>(db)
            .unwrap_or_default())
    })
    .unwrap_or_default();

    for comment in comments {
        if !comment.contains("was forever, now expires at") {
            return comment;
        }
    }
    "No reason".to_string()
}

/// Start the web server if enabled in config
pub fn spawn_webserver(cfg: Arc<ServerCfg>, log: Logger) {
    if let Some(ref web_cfg) = cfg.web_server {
        if web_cfg.enabled {
            let bind_addr: SocketAddr = web_cfg
                .bind_address
                .parse()
                .expect("Invalid web server bind address");

            let cfg_clone = cfg.clone();
            let web_cfg_clone = web_cfg.clone();

            std::thread::spawn(move || {
                let runtime = tokio::runtime::Runtime::new().unwrap();
                runtime.block_on(async {
                    slog::info!(log, "Starting web server on {}", bind_addr);

                    // Create routes
                    let routes = create_routes(cfg_clone, web_cfg_clone);

                    warp::serve(routes).run(bind_addr).await;
                });
            });
        }
    }
}

/// Create all HTTP routes
fn create_routes(
    cfg: Arc<ServerCfg>,
    web_cfg: crate::config::WebServerCfg,
) -> impl Filter<Extract = impl Reply, Error = Rejection> + Clone {
    // Main page route - handle auth inside the handler
    let index = warp::get()
        .and(warp::path::end())
        .and(warp::header::optional::<String>("authorization"))
        .and(with_config(cfg.clone()))
        .and(with_web_config(web_cfg.clone()))
        .and(warp::query::<HashMap<String, String>>())
        .and_then(handle_index);

    index.recover(handle_rejection)
}

/// Provide web config to handlers
fn with_web_config(
    web_cfg: crate::config::WebServerCfg,
) -> impl Filter<Extract = (crate::config::WebServerCfg,), Error = std::convert::Infallible> + Clone
{
    warp::any().map(move || web_cfg.clone())
}

/// Provide config to handlers
fn with_config(
    cfg: Arc<ServerCfg>,
) -> impl Filter<Extract = (Arc<ServerCfg>,), Error = std::convert::Infallible> + Clone {
    warp::any().map(move || cfg.clone())
}

/// Handle index page with query parameters
async fn handle_index(
    auth_header: Option<String>,
    cfg: Arc<ServerCfg>,
    web_cfg: crate::config::WebServerCfg,
    params: HashMap<String, String>,
) -> Result<Box<dyn Reply>, Rejection> {
    // Check authentication - skip if username/password are empty (auth disabled)
    let authenticated = if web_cfg.username.is_empty() && web_cfg.password.is_empty() {
        true // Auth disabled
    } else if let Some(auth) = auth_header {
        if let Some(encoded) = auth.strip_prefix("Basic ") {
            let expected =
                BASE64_STANDARD.encode(format!("{}:{}", web_cfg.username, web_cfg.password));
            encoded == expected
        } else {
            false
        }
    } else {
        false
    };

    if !authenticated {
        // Return 401 to prompt for credentials
        return Ok(Box::new(warp::reply::with_header(
            warp::reply::with_status("", StatusCode::UNAUTHORIZED),
            "WWW-Authenticate",
            "Basic realm=\"ChanTracker\"",
        )));
    }

    let html = if let Some(oper) = params.get("oper") {
        generate_oper_view(&cfg, &web_cfg.channel, oper)
    } else if let Some(id) = params.get("id") {
        if let Ok(ban_id) = id.parse::<i32>() {
            generate_ban_detail(&cfg, &web_cfg.channel, ban_id)
        } else {
            let show_all = params.get("show") == Some(&"all".to_string());
            generate_channel_view(&cfg, &web_cfg.channel, show_all)
        }
    } else if let Some(search) = params.get("search") {
        generate_general_search(&cfg, &web_cfg.channel, search)
    } else {
        let show_all = params.get("show") == Some(&"all".to_string());
        generate_channel_view(&cfg, &web_cfg.channel, show_all)
    };

    Ok(Box::new(warp::reply::html(html)))
}

/// Generate channel view showing all bans for a channel
fn generate_channel_view(cfg: &ServerCfg, channel: &str, show_all: bool) -> String {
    use schema::ban_entries::dsl;

    let bans: Vec<models::BanEntry> = modules::with_database(cfg, |db| {
        let mut query = dsl::ban_entries
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::channel.eq(channel))
            .order_by(dsl::id.desc())
            .limit(500)
            .into_boxed();

        if !show_all {
            query = query.filter(dsl::removed_at.is_null());
        }

        Ok(query.load::<models::BanEntry>(db).unwrap_or_default())
    })
    .unwrap_or_default();

    let mut ban_rows = String::new();
    for ban in &bans {
        let kind_name = match ban.kind.as_str() {
            "b" => "Ban",
            "q" => "Quiet",
            "e" => "Exempt",
            "I" => "Invite",
            _ => "Ban",
        };

        let time_remaining = if let Some(ref end_at) = ban.end_at {
            if let Ok(end) = chrono::DateTime::parse_from_rfc3339(end_at) {
                let duration = end.signed_duration_since(Utc::now());
                if duration.num_days() > 36500 {
                    "Permanent".to_string()
                } else if duration.num_seconds() > 0 {
                    format_duration(duration.num_seconds())
                } else {
                    "Expired".to_string()
                }
            } else {
                "Unknown".to_string()
            }
        } else {
            "Permanent".to_string()
        };

        let reason = get_ban_reason(cfg, ban.id);
        let oper_nick = ban.oper.split('!').next().unwrap_or(&ban.oper);

        let status_html = if show_all {
            if ban.removed_at.is_some() {
                format!("<td><span style=\"color: #999;\">Removed</span></td>")
            } else {
                "<td><span style=\"color: #28a745;\">Active</span></td>".to_string()
            }
        } else {
            String::new()
        };

        ban_rows.push_str(&format!(
            "<tr>
                <td><a href=\"/?id={}\">{}</a></td>
                <td>{}</td>
                <td>{}</td>
                <td><a href=\"/?oper={}\">{}</a></td>
                <td>{}</td>
                <td>{}</td>
                {}
            </tr>\n",
            ban.id,
            ban.id,
            kind_name,
            html_escape(&ban.mask),
            urlencoding::encode(&ban.oper),
            html_escape(oper_nick),
            time_remaining,
            html_escape(&reason),
            status_html
        ));
    }

    let status_header = if show_all { "<th>Status</th>" } else { "" };

    let count_text = if show_all {
        format!(
            "{} ban(s) ({} active, {} removed)",
            bans.len(),
            bans.iter().filter(|b| b.removed_at.is_none()).count(),
            bans.iter().filter(|b| b.removed_at.is_some()).count()
        )
    } else {
        format!("{} active ban(s)", bans.len())
    };

    let active_checked = if show_all { "" } else { "checked" };
    let all_checked = if show_all { "checked" } else { "" };

    format!(
        r#"<!DOCTYPE html>
<html>
<head>
    <meta charset="UTF-8">
    <title>ChanTracker - {}</title>
    <style>
        body {{ font-family: Arial, sans-serif; margin: 20px; background: #f5f5f5; }}
        .container {{ max-width: 1400px; margin: 0 auto; background: white; padding: 20px; border-radius: 5px; box-shadow: 0 2px 4px rgba(0,0,0,0.1); }}
        h1 {{ color: #333; border-bottom: 2px solid #007bff; padding-bottom: 10px; }}
        table {{ width: 100%; border-collapse: collapse; margin: 20px 0; }}
        th {{ background: #007bff; color: white; padding: 12px; text-align: left; }}
        td {{ padding: 10px; border-bottom: 1px solid #ddd; }}
        tr:hover {{ background: #f8f9fa; }}
        a {{ color: #007bff; text-decoration: none; }}
        a:hover {{ text-decoration: underline; }}
        .back-link {{ margin: 10px 0; }}
        .search-box {{ margin: 20px 0; padding: 15px; background: #f8f9fa; border-radius: 5px; }}
        input[type="text"] {{ padding: 8px; width: 300px; border: 1px solid #ccc; border-radius: 3px; }}
        input[type="submit"] {{ padding: 8px 20px; background: #007bff; color: white; border: none; border-radius: 3px; cursor: pointer; }}
        input[type="submit"]:hover {{ background: #0056b3; }}
        .filter-box {{ margin: 20px 0; padding: 15px; background: #f8f9fa; border-radius: 5px; }}
        .filter-box label {{ margin-right: 15px; cursor: pointer; }}
    </style>
</head>
<body>
    <div class="container">
        <h1>Bans for {}</h1>

        <div class="search-box">
            <form method="get">
                <input type="text" name="search" placeholder="Search bans, operators, masks...">
                <input type="submit" value="Search">
            </form>
        </div>

        <div class="filter-box">
            <form method="get">
                <label>
                    <input type="radio" name="show" value="active" {} onchange="this.form.submit()">
                    Show only active bans
                </label>
                <label>
                    <input type="radio" name="show" value="all" {} onchange="this.form.submit()">
                    Show all
                </label>
            </form>
        </div>

        <p>{}</p>
        <table>
            <thead>
                <tr>
                    <th>ID</th>
                    <th>Type</th>
                    <th>Mask</th>
                    <th>Operator</th>
                    <th>Expires</th>
                    <th>Reason</th>
                    {}
                </tr>
            </thead>
            <tbody>
                {}
            </tbody>
        </table>
    </div>
</body>
</html>"#,
        html_escape(channel),
        html_escape(channel),
        active_checked,
        all_checked,
        count_text,
        status_header,
        ban_rows
    )
}

/// Generate ban detail view
fn generate_ban_detail(cfg: &ServerCfg, channel: &str, ban_id: i32) -> String {
    use schema::ban_entries::dsl;

    let ban: Option<models::BanEntry> = modules::with_database(cfg, |db| {
        Ok(dsl::ban_entries
            .filter(dsl::id.eq(ban_id))
            .filter(dsl::channel.eq(channel))
            .first::<models::BanEntry>(db)
            .optional()
            .unwrap_or(None))
    })
    .unwrap_or(None);

    let ban = match ban {
        Some(b) => b,
        None => {
            return format!(
                "<html><body><h1>Ban #{} not found</h1></body></html>",
                ban_id
            )
        }
    };

    let kind_name = match ban.kind.as_str() {
        "b" => "Ban",
        "q" => "Quiet",
        "e" => "Exempt",
        "I" => "Invite",
        _ => "Ban",
    };

    let status = if ban.removed_at.is_some() {
        format!(
            "Removed by {} on {}",
            html_escape(&ban.removed_by.unwrap_or_default()),
            html_escape(&ban.removed_at.unwrap_or_default())
        )
    } else {
        "Active".to_string()
    };

    let expires_display = if let Some(ref end_at) = ban.end_at {
        html_escape(end_at)
    } else {
        "Permanent".to_string()
    };

    // Get comments
    use schema::ban_comments::dsl as comments_dsl;
    let comments: Vec<models::BanComment> = modules::with_database(cfg, |db| {
        Ok(comments_dsl::ban_comments
            .filter(comments_dsl::ban_id.eq(ban_id))
            .order_by(comments_dsl::id.asc())
            .load::<models::BanComment>(db)
            .unwrap_or_default())
    })
    .unwrap_or_default();

    let mut comment_html = String::new();
    for comment in comments {
        comment_html.push_str(&format!(
            "<div class=\"comment\">
                <strong>{}</strong> ({}): {}
            </div>\n",
            html_escape(&comment.oper),
            html_escape(&comment.at),
            html_escape(&comment.comment)
        ));
    }

    // Get affected users
    use schema::ban_nicks::dsl as nicks_dsl;
    let affected: Vec<models::BanNick> = modules::with_database(cfg, |db| {
        Ok(nicks_dsl::ban_nicks
            .filter(nicks_dsl::ban_id.eq(ban_id))
            .order_by(nicks_dsl::id.desc())
            .limit(50)
            .load::<models::BanNick>(db)
            .unwrap_or_default())
    })
    .unwrap_or_default();

    let mut affected_html = String::new();
    for user in affected {
        // Extract nick from full_mask (nick!user@host format)
        let nick = user.full_mask.split('!').next().unwrap_or(&user.full_mask);
        affected_html.push_str(&format!("<li>{}</li>\n", html_escape(nick)));
    }

    format!(
        r#"<!DOCTYPE html>
<html>
<head>
    <meta charset="UTF-8">
    <title>ChanTracker - Ban #{}</title>
    <style>
        body {{ font-family: Arial, sans-serif; margin: 20px; background: #f5f5f5; }}
        .container {{ max-width: 900px; margin: 0 auto; background: white; padding: 20px; border-radius: 5px; box-shadow: 0 2px 4px rgba(0,0,0,0.1); }}
        h1 {{ color: #333; border-bottom: 2px solid #007bff; padding-bottom: 10px; }}
        .ban-info {{ margin: 20px 0; }}
        .ban-info div {{ margin: 10px 0; padding: 8px; background: #f8f9fa; border-left: 3px solid #007bff; }}
        .ban-info strong {{ display: inline-block; width: 150px; }}
        .comment {{ margin: 10px 0; padding: 10px; background: #fff3cd; border-left: 3px solid #ffc107; }}
        ul {{ list-style-type: none; padding: 0; }}
        li {{ margin: 5px 0; padding: 5px; background: #f8f9fa; }}
        a {{ color: #007bff; text-decoration: none; }}
        a:hover {{ text-decoration: underline; }}
        .back-link {{ margin: 10px 0; }}
    </style>
</head>
<body>
    <div class="container">
        <div class="back-link"><a href="/">← Back to ban list</a></div>
        <h1>Ban #{} Details</h1>

        <div class="ban-info">
            <div><strong>Channel:</strong> {}</div>
            <div><strong>Type:</strong> {}</div>
            <div><strong>Mask:</strong> {}</div>
            <div><strong>Operator:</strong> <a href="/?oper={}">{}</a></div>
            <div><strong>Created:</strong> {}</div>
            <div><strong>Expires:</strong> {}</div>
            <div><strong>Status:</strong> {}</div>
            <div><strong>Reason:</strong> {}</div>
        </div>

        <h2>Comments</h2>
        {}

        <h2>Affected Users</h2>
        <ul>
            {}
        </ul>
    </div>
</body>
</html>"#,
        ban_id,
        ban_id,
        html_escape(&ban.channel),
        kind_name,
        html_escape(&ban.mask),
        urlencoding::encode(&ban.oper),
        html_escape(&ban.oper),
        html_escape(&ban.begin_at),
        expires_display,
        status,
        html_escape(&get_ban_reason(cfg, ban.id)),
        if comment_html.is_empty() {
            "<p>No comments</p>".to_string()
        } else {
            comment_html
        },
        if affected_html.is_empty() {
            "<li>No affected users recorded</li>".to_string()
        } else {
            affected_html
        }
    )
}

/// Generate operator view showing all bans by an operator
fn generate_oper_view(cfg: &ServerCfg, channel: &str, oper: &str) -> String {
    use schema::ban_entries::dsl;

    let bans: Vec<models::BanEntry> = modules::with_database(cfg, |db| {
        Ok(dsl::ban_entries
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::channel.eq(channel))
            .filter(dsl::oper.eq(oper))
            .order_by(dsl::id.desc())
            .limit(500)
            .load::<models::BanEntry>(db)
            .unwrap_or_default())
    })
    .unwrap_or_default();

    let mut ban_rows = String::new();
    for ban in &bans {
        let kind_name = match ban.kind.as_str() {
            "b" => "Ban",
            "q" => "Quiet",
            "e" => "Exempt",
            "I" => "Invite",
            _ => "Ban",
        };

        let status = if ban.removed_at.is_some() {
            "Removed"
        } else {
            "Active"
        };

        let reason = get_ban_reason(cfg, ban.id);

        ban_rows.push_str(&format!(
            "<tr>
                <td><a href=\"/?id={}\">{}</a></td>
                <td>{}</td>
                <td>{}</td>
                <td>{}</td>
                <td>{}</td>
            </tr>\n",
            ban.id,
            ban.id,
            kind_name,
            html_escape(&ban.mask),
            status,
            html_escape(&reason)
        ));
    }

    format!(
        r#"<!DOCTYPE html>
<html>
<head>
    <meta charset="UTF-8">
    <title>ChanTracker - Bans by {}</title>
    <style>
        body {{ font-family: Arial, sans-serif; margin: 20px; background: #f5f5f5; }}
        .container {{ max-width: 1400px; margin: 0 auto; background: white; padding: 20px; border-radius: 5px; box-shadow: 0 2px 4px rgba(0,0,0,0.1); }}
        h1 {{ color: #333; border-bottom: 2px solid #007bff; padding-bottom: 10px; }}
        table {{ width: 100%; border-collapse: collapse; margin: 20px 0; }}
        th {{ background: #007bff; color: white; padding: 12px; text-align: left; }}
        td {{ padding: 10px; border-bottom: 1px solid #ddd; }}
        tr:hover {{ background: #f8f9fa; }}
        a {{ color: #007bff; text-decoration: none; }}
        a:hover {{ text-decoration: underline; }}
        .back-link {{ margin: 10px 0; }}
    </style>
</head>
<body>
    <div class="container">
        <div class="back-link"><a href="/">← Back to ban list</a></div>
        <h1>Bans by {}</h1>
        <p>Showing {} ban(s)</p>
        <table>
            <thead>
                <tr>
                    <th>ID</th>
                    <th>Type</th>
                    <th>Mask</th>
                    <th>Status</th>
                    <th>Reason</th>
                </tr>
            </thead>
            <tbody>
                {}
            </tbody>
        </table>
    </div>
</body>
</html>"#,
        html_escape(oper),
        html_escape(oper),
        bans.len(),
        ban_rows
    )
}

/// Generate general search results
fn generate_general_search(cfg: &ServerCfg, channel: &str, search: &str) -> String {
    use schema::ban_entries::dsl;

    let search_term = format!("%{}%", search);
    let bans: Vec<models::BanEntry> = modules::with_database(cfg, |db| {
        Ok(dsl::ban_entries
            .filter(dsl::server_addr.eq(&cfg.address))
            .filter(dsl::channel.eq(channel))
            .filter(
                dsl::mask
                    .like(&search_term)
                    .or(dsl::oper.like(&search_term)),
            )
            .order_by(dsl::id.desc())
            .limit(100)
            .load::<models::BanEntry>(db)
            .unwrap_or_default())
    })
    .unwrap_or_default();

    let mut ban_rows = String::new();
    for ban in &bans {
        let kind_name = match ban.kind.as_str() {
            "b" => "Ban",
            "q" => "Quiet",
            "e" => "Exempt",
            "I" => "Invite",
            _ => "Ban",
        };

        let reason = get_ban_reason(cfg, ban.id);

        ban_rows.push_str(&format!(
            "<tr>
                <td><a href=\"/?id={}\">{}</a></td>
                <td>{}</td>
                <td>{}</td>
                <td>{}</td>
            </tr>\n",
            ban.id,
            ban.id,
            kind_name,
            html_escape(&ban.mask),
            html_escape(&reason)
        ));
    }

    format!(
        r#"<!DOCTYPE html>
<html>
<head>
    <meta charset="UTF-8">
    <title>ChanTracker - Search Results</title>
    <style>
        body {{ font-family: Arial, sans-serif; margin: 20px; background: #f5f5f5; }}
        .container {{ max-width: 1400px; margin: 0 auto; background: white; padding: 20px; border-radius: 5px; box-shadow: 0 2px 4px rgba(0,0,0,0.1); }}
        h1 {{ color: #333; border-bottom: 2px solid #007bff; padding-bottom: 10px; }}
        table {{ width: 100%; border-collapse: collapse; margin: 20px 0; }}
        th {{ background: #007bff; color: white; padding: 12px; text-align: left; }}
        td {{ padding: 10px; border-bottom: 1px solid #ddd; }}
        tr:hover {{ background: #f8f9fa; }}
        a {{ color: #007bff; text-decoration: none; }}
        a:hover {{ text-decoration: underline; }}
        .back-link {{ margin: 10px 0; }}
    </style>
</head>
<body>
    <div class="container">
        <div class="back-link"><a href="/">← Back to ban list</a></div>
        <h1>Search Results for '{}'</h1>
        <p>Found {} result(s)</p>
        <table>
            <thead>
                <tr>
                    <th>ID</th>
                    <th>Type</th>
                    <th>Mask</th>
                    <th>Reason</th>
                </tr>
            </thead>
            <tbody>
                {}
            </tbody>
        </table>
    </div>
</body>
</html>"#,
        html_escape(search),
        bans.len(),
        ban_rows
    )
}

/// Handle authentication rejection
async fn handle_rejection(_err: Rejection) -> Result<warp::http::Response<String>, Rejection> {
    use warp::http::Response;

    // For any rejection (including auth failures), return UNAUTHORIZED with WWW-Authenticate header
    // This will prompt the browser for credentials
    Ok(Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header("WWW-Authenticate", "Basic realm=\"ChanTracker\"")
        .body("Unauthorized - Please provide valid credentials".to_string())
        .unwrap())
}

/// HTML escape helper
fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

/// Format duration in human-readable form
fn format_duration(seconds: i64) -> String {
    if seconds >= 31536000 {
        format!("{}y", seconds / 31536000)
    } else if seconds >= 604800 {
        format!("{}w", seconds / 604800)
    } else if seconds >= 86400 {
        format!("{}d", seconds / 86400)
    } else if seconds >= 3600 {
        format!("{}h", seconds / 3600)
    } else if seconds >= 60 {
        format!("{}m", seconds / 60)
    } else {
        format!("{}s", seconds)
    }
}

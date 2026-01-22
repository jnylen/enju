use chrono::{TimeZone, Utc};
use clap::Parser;
use diesel::prelude::*;
use diesel::sqlite::SqliteConnection;
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use std::path::PathBuf;

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!();

#[derive(Parser, Debug)]
#[command(name = "migrate_bans")]
#[command(about = "Migrate bans from ChanTracker.db to enju database")]
struct Args {
    #[arg(short, long)]
    #[arg(default_value = "suzuka.db")]
    database: PathBuf,

    #[arg(long)]
    #[arg(default_value = "cc/ChanTracker.db")]
    source: PathBuf,

    #[arg(short, long)]
    server_addr: String,

    #[arg(long, value_name = "CHANNEL")]
    channel: Option<String>,

    #[arg(long)]
    #[arg(default_value = "100")]
    batch_size: usize,

    #[arg(long)]
    dry_run: bool,
}

struct Stats {
    bans_processed: usize,
    bans_migrated: usize,
    comments_migrated: usize,
    nicks_migrated: usize,
    errors: usize,
}

fn unix_to_rfc3339(timestamp: f64) -> String {
    let secs = timestamp as i64;
    let nsecs = ((timestamp - secs as f64) * 1_000_000_000.0) as u32;
    match Utc.timestamp_opt(secs, nsecs).single() {
        Some(dt) => dt.to_rfc3339(),
        None => "1970-01-01T00:00:00Z".to_string(),
    }
}

fn is_permanent_ban(begin_at: f64, end_at: f64) -> bool {
    const PERMANENT_THRESHOLD: f64 = 100.0 * 365.0 * 24.0 * 60.0 * 60.0;
    const EPOCH_100_YEARS: f64 = 3_253_682_400.0;
    (begin_at - end_at).abs() < 1.0 || end_at > EPOCH_100_YEARS || end_at > PERMANENT_THRESHOLD
}

struct SourceBan {
    id: i32,
    channel: String,
    oper: String,
    kind: String,
    mask: String,
    begin_at: f64,
    end_at: f64,
    removed_at: Option<f64>,
    removed_by: Option<String>,
}

#[allow(dead_code)]
struct SourceComment {
    ban_id: i32,
    oper: String,
    at: f64,
    comment: String,
}

#[allow(dead_code)]
struct SourceNick {
    ban_id: i32,
    full: String,
    log: String,
}

fn main() -> Result<(), String> {
    let args = Args::parse();

    println!("Ban Migration Tool");
    if args.dry_run {
        println!("(DRY RUN - no changes will be made)");
    }
    println!("====================");
    println!();
    println!("Target database: {:?}", args.database);
    println!("Source database: {:?}", args.source);
    println!("Server address: {}", args.server_addr);
    if let Some(ref channel) = args.channel {
        println!("Channel filter: {}", channel);
    }
    println!("Batch size: {}", args.batch_size);
    println!();

    let target_db = args.database.to_string_lossy().to_string();
    let source_db = args.source.to_string_lossy().to_string();

    if !args.dry_run {
        let mut conn = SqliteConnection::establish(&target_db)
            .map_err(|e| format!("Failed to connect to database: {}", e))?;

        conn.run_pending_migrations(MIGRATIONS)
            .map_err(|e| format!("Failed to run migrations: {}", e))?;
    }

    let mut stats = Stats {
        bans_processed: 0,
        bans_migrated: 0,
        comments_migrated: 0,
        nicks_migrated: 0,
        errors: 0,
    };

    let mut offset = 0;
    let mut batch_num = 0;
    let mut total_migrated = 0;

    loop {
        let where_clause = if let Some(channel) = &args.channel {
            format!("WHERE channel = '{}'", channel.replace("'", "''"))
        } else {
            String::new()
        };

        let query = format!(
            "SELECT id, channel, oper, kind, mask, begin_at, end_at, removed_at, removed_by
             FROM bans {}
             ORDER BY id
             LIMIT {} OFFSET {}",
            where_clause, args.batch_size, offset
        );

        let output = std::process::Command::new("sqlite3")
            .arg(&source_db)
            .arg(&query)
            .output()
            .map_err(|e| format!("Failed to run sqlite3: {}", e))?;

        if !output.status.success() {
            return Err(format!(
                "sqlite3 query failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        if stdout.trim().is_empty() {
            break;
        }

        batch_num += 1;

        let bans: Vec<SourceBan> = stdout
            .trim()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let parts: Vec<&str> = line.split('|').collect();
                if parts.len() < 9 {
                    return None;
                }
                Some(SourceBan {
                    id: parts[0].parse().ok()?,
                    channel: parts[1].to_string(),
                    oper: parts[2].to_string(),
                    kind: parts[3].to_string(),
                    mask: parts[4].to_string(),
                    begin_at: parts[5].parse().ok()?,
                    end_at: parts[6].parse().ok()?,
                    removed_at: parts[7].parse().ok(),
                    removed_by: if parts[8].is_empty() {
                        None
                    } else {
                        Some(parts[8].to_string())
                    },
                })
            })
            .filter_map(|b| b)
            .collect();

        if bans.is_empty() {
            break;
        }

        println!("Batch {}: Processing {} bans...", batch_num, bans.len());

        for ban in &bans {
            stats.bans_processed += 1;

            let begin_at_str = unix_to_rfc3339(ban.begin_at);
            let end_at_str = if is_permanent_ban(ban.begin_at, ban.end_at) {
                String::from("NULL")
            } else {
                format!("'{}'", unix_to_rfc3339(ban.end_at))
            };
            let removed_at_str = ban
                .removed_at
                .map(unix_to_rfc3339)
                .map(|s| format!("'{}'", s))
                .unwrap_or_else(|| String::from("NULL"));
            let removed_by_str = ban
                .removed_by
                .as_deref()
                .map(|s| format!("'{}'", s.replace("'", "''")))
                .unwrap_or_else(|| String::from("NULL"));

            if args.dry_run {
                stats.bans_migrated += 1;

                let comment_count: i64 = std::process::Command::new("sqlite3")
                    .arg(&source_db)
                    .arg(&format!(
                        "SELECT COUNT(*) FROM comments WHERE ban_id = {}",
                        ban.id
                    ))
                    .output()
                    .ok()
                    .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
                    .unwrap_or(0);
                stats.comments_migrated += comment_count as usize;

                let nick_count: i64 = std::process::Command::new("sqlite3")
                    .arg(&source_db)
                    .arg(&format!(
                        "SELECT COUNT(*) FROM nicks WHERE ban_id = {}",
                        ban.id
                    ))
                    .output()
                    .ok()
                    .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
                    .unwrap_or(0);
                stats.nicks_migrated += nick_count as usize;
            } else {
                let insert_result = std::process::Command::new("sqlite3")
                    .arg(&target_db)
                    .arg(&format!(
                        "INSERT INTO ban_entries (id, server_addr, channel, kind, mask, oper, begin_at, end_at, removed_at, removed_by)
                         VALUES ({}, '{}', '{}', '{}', '{}', '{}', '{}', {}, {}, {})",
                        ban.id,
                        args.server_addr.replace("'", "''"),
                        ban.channel.replace("'", "''"),
                        ban.kind.replace("'", "''"),
                        ban.mask.replace("'", "''"),
                        ban.oper.replace("'", "''"),
                        begin_at_str,
                        end_at_str,
                        removed_at_str,
                        removed_by_str
                    ))
                    .output();

                match insert_result {
                    Ok(output) if output.status.success() => {
                        stats.bans_migrated += 1;
                        total_migrated += 1;

                        let comments_output = std::process::Command::new("sqlite3")
                            .arg(&source_db)
                            .arg(&format!(
                                "SELECT ban_id, oper, at, comment FROM comments WHERE ban_id = {}",
                                ban.id
                            ))
                            .output()
                            .map_err(|e| format!("Failed to query comments: {}", e))?;

                        if comments_output.status.success() {
                            for line in String::from_utf8_lossy(&comments_output.stdout)
                                .lines()
                                .filter(|l| !l.trim().is_empty())
                            {
                                let parts: Vec<&str> = line.split('|').collect();
                                if parts.len() >= 4 {
                                    let at_str = unix_to_rfc3339(parts[2].parse().unwrap_or(0.0));
                                    let comment_insert = std::process::Command::new("sqlite3")
                                        .arg(&target_db)
                                        .arg(&format!(
                                            "INSERT INTO ban_comments (ban_id, oper, comment, at) VALUES ({}, '{}', '{}', '{}')",
                                            parts[0],
                                            parts[1].replace("'", "''"),
                                            parts[3].replace("'", "''"),
                                            at_str
                                        ))
                                        .output();

                                    if comment_insert.map(|o| o.status.success()).unwrap_or(false) {
                                        stats.comments_migrated += 1;
                                    }
                                }
                            }
                        }

                        let nicks_output = std::process::Command::new("sqlite3")
                            .arg(&source_db)
                            .arg(&format!(
                                "SELECT ban_id, full, log FROM nicks WHERE ban_id = {}",
                                ban.id
                            ))
                            .output()
                            .map_err(|e| format!("Failed to query nicks: {}", e))?;

                        if nicks_output.status.success() {
                            for line in String::from_utf8_lossy(&nicks_output.stdout)
                                .lines()
                                .filter(|l| !l.trim().is_empty())
                            {
                                let parts: Vec<&str> = line.split('|').collect();
                                if parts.len() >= 3 {
                                    let log_str = if parts[2].is_empty() {
                                        String::from("NULL")
                                    } else {
                                        format!("'{}'", parts[2].replace("'", "''"))
                                    };
                                    let nick_insert = std::process::Command::new("sqlite3")
                                        .arg(&target_db)
                                        .arg(&format!(
                                            "INSERT INTO ban_nicks (ban_id, full_mask, log) VALUES ({}, '{}', {})",
                                            parts[0],
                                            parts[1].replace("'", "''"),
                                            log_str
                                        ))
                                        .output();

                                    if nick_insert.map(|o| o.status.success()).unwrap_or(false) {
                                        stats.nicks_migrated += 1;
                                    }
                                }
                            }
                        }
                    }
                    Ok(output) => {
                        let stderr = String::from_utf8_lossy(&output.stderr);
                        if stderr.contains("UNIQUE constraint failed") {
                            eprintln!("  Skipping ban {} (already exists)", ban.id);
                        } else {
                            eprintln!("  Error migrating ban {}: {}", ban.id, stderr.trim());
                            stats.errors += 1;
                        }
                    }
                    Err(e) => {
                        eprintln!("  Error migrating ban {}: {}", ban.id, e);
                        stats.errors += 1;
                    }
                }
            }
        }

        println!("  Batch complete: {} bans processed", bans.len());
        offset += args.batch_size;
    }

    println!();
    println!("Migration Statistics:");
    println!("=====================");
    println!("Bans processed:      {}", stats.bans_processed);
    println!("Bans migrated:       {}", stats.bans_migrated);
    println!("Comments migrated:   {}", stats.comments_migrated);
    println!("Nicks migrated:      {}", stats.nicks_migrated);
    println!("Errors:              {}", stats.errors);
    println!();

    if args.dry_run {
        println!("No changes made (dry run mode).");
    } else {
        println!("Migration complete! {} bans migrated.", total_migrated);
    }

    Ok(())
}

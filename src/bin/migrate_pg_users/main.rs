use chrono::DateTime;
use clap::Parser;
use diesel::insert_into;
use diesel::query_dsl::RunQueryDsl;
use diesel::sqlite::SqliteConnection;
use diesel::table;
use diesel::Connection;
use diesel::Insertable;
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
use std::fs::File;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

table! {
    seen_users (server_addr, channel, nick) {
        server_addr -> Text,
        channel -> Text,
        nick -> Text,
        message -> Text,
        time -> Text,
    }
}

#[derive(Debug, Insertable)]
#[diesel(table_name = seen_users)]
struct NewSeenUser<'a> {
    server_addr: &'a str,
    channel: &'a str,
    nick: &'a str,
    message: &'a str,
    time: &'a str,
}

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!();

#[derive(Parser, Debug)]
#[command(name = "migrate_pg_users")]
#[command(author, version, about, long_about = None)]
struct Args {
    #[arg(short, long)]
    #[arg(default_value = "enju.db")]
    database: PathBuf,

    #[arg(short, long)]
    #[arg(value_name = "SERVER_ADDR")]
    server_addr: Option<String>,

    #[arg()]
    dump_file: PathBuf,
}

fn establish_connection(database_path: &PathBuf) -> Result<SqliteConnection, String> {
    let mut conn = SqliteConnection::establish(&database_path.to_string_lossy())
        .map_err(|e| format!("Failed to connect to database: {}", e))?;

    conn.run_pending_migrations(MIGRATIONS)
        .map_err(|e| format!("Failed to run migrations: {}", e))?;

    Ok(conn)
}

fn parse_pg_null(field: &str) -> Option<&str> {
    if field == "\\N" {
        None
    } else {
        Some(field)
    }
}

fn parse_timestamp(ts: &str) -> Result<String, String> {
    // PostgreSQL uses timezone offsets like "-07" but chrono expects "-0700"
    // Convert "-07" to "-0700"
    let normalized_ts = if ts.len() >= 3 {
        let tz_part = &ts[ts.len().saturating_sub(3)..];
        if (tz_part.starts_with('-') || tz_part.starts_with('+')) && tz_part.len() == 3 {
            // "-07" -> "-0700"
            format!("{}{}", &ts[..ts.len() - 3], format!("{}00", tz_part))
        } else {
            ts.to_string()
        }
    } else {
        ts.to_string()
    };

    // Try RFC3339 first
    if let Ok(dt) = DateTime::parse_from_rfc3339(&normalized_ts) {
        return Ok(dt.with_timezone(&chrono::Utc).to_rfc3339());
    }

    // Try PostgreSQL-like formats
    let formats = [
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%:z",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
    ];

    for format in &formats {
        if let Ok(dt) = DateTime::parse_from_str(&normalized_ts, format) {
            return Ok(dt.with_timezone(&chrono::Utc).to_rfc3339());
        }
    }

    Err(format!("Failed to parse timestamp '{}'", ts))
}

fn process_line(
    line: &str,
    server_addr: &str,
    conn: &mut SqliteConnection,
    stats: &mut Stats,
) -> Result<(), String> {
    let fields: Vec<&str> = line.split('\t').collect();

    if fields.len() < 11 {
        return Err(format!(
            "Line has insufficient fields: expected >= 11, got {}",
            fields.len()
        ));
    }

    let nick = parse_pg_null(fields[2]).unwrap_or("");
    let last_channel = parse_pg_null(fields[9]).unwrap_or("");
    let last_message = parse_pg_null(fields[10]).unwrap_or("");
    let last_seen = parse_pg_null(fields[8]).unwrap_or("");

    if nick.is_empty() || last_channel.is_empty() || last_message.is_empty() {
        stats.skipped_empty += 1;
        return Ok(());
    }

    let time = match parse_timestamp(last_seen) {
        Ok(t) => t,
        Err(_) => {
            stats.errors += 1;
            return Err(format!("Failed to parse timestamp: {}", last_seen));
        }
    };

    let new_seen = NewSeenUser {
        server_addr,
        channel: last_channel,
        nick,
        message: last_message,
        time: &time,
    };

    let result = insert_into(seen_users::table)
        .values(&new_seen)
        .on_conflict((
            seen_users::server_addr,
            seen_users::channel,
            seen_users::nick,
        ))
        .do_nothing()
        .execute(conn);

    match result {
        Ok(rows_affected) => {
            if rows_affected == 0 {
                stats.skipped_exists += 1;
            } else {
                stats.imported += 1;
            }
        }
        Err(e) => {
            return Err(format!("Failed to insert user: {}", e));
        }
    }

    Ok(())
}

struct Stats {
    processed: usize,
    imported: usize,
    skipped_exists: usize,
    skipped_empty: usize,
    errors: usize,
}

fn main() -> Result<(), String> {
    let args = Args::parse();

    let server_addr = match &args.server_addr {
        Some(addr) => addr.clone(),
        None => {
            return Err(
                "Error: --server-addr is required. Use the 'address' field from your enju.toml server config.".to_string()
            )
        }
    };

    println!("PostgreSQL to SQLite User Migration Tool");
    println!("=========================================");
    println!();
    println!("Database: {:?}", args.database);
    println!("Server address: {}", server_addr);
    println!("Dump file: {:?}", args.dump_file);
    println!();

    if !args.dump_file.exists() {
        return Err(format!("Dump file does not exist: {:?}", args.dump_file));
    }

    let file =
        File::open(&args.dump_file).map_err(|e| format!("Failed to open dump file: {}", e))?;

    let reader = io::BufReader::new(file);

    println!("Connecting to database...");

    let mut conn = establish_connection(&args.database)?;

    println!("Processing dump file...");
    println!();

    let mut stats = Stats {
        processed: 0,
        imported: 0,
        skipped_exists: 0,
        skipped_empty: 0,
        errors: 0,
    };

    let mut line_num = 0;

    for line in reader.lines() {
        line_num += 1;
        let line = line.map_err(|e| format!("Failed to read line {}: {}", line_num, e))?;

        if line.is_empty() {
            continue;
        }

        stats.processed += 1;

        if stats.processed % 1000 == 0 {
            print!(".");
            io::stdout()
                .flush()
                .map_err(|e| format!("Failed to flush stdout: {}", e))?;
        }

        match process_line(&line, &server_addr, &mut conn, &mut stats) {
            Ok(()) => {}
            Err(e) => {
                eprintln!("Warning at line {}: {}", line_num, e);
                stats.errors += 1;
            }
        }
    }

    println!();
    println!();
    println!("Migration Statistics:");
    println!("=====================");
    println!("Lines processed:    {}", stats.processed);
    println!("Users imported:     {}", stats.imported);
    println!("Skipped (exists):   {}", stats.skipped_exists);
    println!("Skipped (empty):    {}", stats.skipped_empty);
    println!("Errors:             {}", stats.errors);
    println!();

    if stats.imported > 0 {
        println!("Migration complete!");
    } else {
        return Err("No users were imported. Check the dump file format.".to_string());
    }

    Ok(())
}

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

fn pg_timestamp_to_rfc3339(pg_ts: &str) -> Option<String> {
    if pg_ts == "\\N" {
        return None;
    }
    let cleaned = pg_ts.replace(" ", "T");
    if cleaned.len() >= 3 {
        let tz_start = cleaned.len() - 3;
        let tz = &cleaned[tz_start..];
        if tz.starts_with('-') && tz[1..].chars().all(|c| c.is_ascii_digit()) {
            return Some(format!("{}{}:00", &cleaned[..tz_start], tz));
        }
    }
    Some(cleaned)
}

table! {
    quotes (id) {
        id -> Integer,
        server_addr -> Text,
        channel -> Text,
        nick -> Text,
        quote -> Text,
        created_at -> Nullable<Text>,
        added_by -> Nullable<Text>,
    }
}

#[derive(Debug, Insertable)]
#[diesel(table_name = quotes)]
struct NewQuote<'a> {
    server_addr: &'a str,
    channel: &'a str,
    nick: &'a str,
    quote: &'a str,
    created_at: Option<&'a str>,
    added_by: Option<&'a str>,
}

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!();

#[derive(Parser, Debug)]
#[command(name = "migrate_pg_quotes")]
#[command(author, version, about, long_about = None)]
struct Args {
    #[arg(short, long)]
    #[arg(default_value = "enju.db")]
    database: PathBuf,

    #[arg(short, long)]
    #[arg(default_value = "##anime")]
    channel: String,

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

fn process_line(
    line: &str,
    channel: &str,
    server_addr: &str,
    conn: &mut SqliteConnection,
    stats: &mut Stats,
) -> Result<(), String> {
    let fields: Vec<&str> = line.split('\t').collect();

    if fields.len() < 7 {
        return Err(format!(
            "Line has insufficient fields: expected >= 7, got {}",
            fields.len()
        ));
    }

    let deleted = parse_pg_null(fields[6]);

    if deleted.is_some() {
        stats.skipped_deleted += 1;
        return Ok(());
    }

    let _pg_server = fields[1];
    let nick = fields[2];
    let created_at = pg_timestamp_to_rfc3339(fields[3]);
    let added_by = parse_pg_null(fields[4]);
    let quote = fields[5];

    if nick.is_empty() || quote.is_empty() {
        stats.skipped_empty += 1;
        return Ok(());
    }

    let new_quote = NewQuote {
        server_addr,
        channel,
        nick,
        quote,
        created_at: created_at.as_deref(),
        added_by,
    };

    insert_into(quotes::table)
        .values(&new_quote)
        .execute(conn)
        .map_err(|e| format!("Failed to insert quote: {}", e))?;

    stats.imported += 1;
    Ok(())
}

struct Stats {
    processed: usize,
    imported: usize,
    skipped_deleted: usize,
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

    println!("PostgreSQL to SQLite Quote Migration Tool");
    println!("==========================================");
    println!();
    println!("Database: {:?}", args.database);
    println!("Server address: {}", server_addr);
    println!("Default channel: {}", args.channel);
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
        skipped_deleted: 0,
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

        if let Err(e) = process_line(&line, &args.channel, &server_addr, &mut conn, &mut stats) {
            eprintln!("Warning at line {}: {}", line_num, e);
            stats.errors += 1;
        }
    }

    println!();
    println!();
    println!("Migration Statistics:");
    println!("=====================");
    println!("Lines processed:    {}", stats.processed);
    println!("Quotes imported:    {}", stats.imported);
    println!("Skipped (deleted):  {}", stats.skipped_deleted);
    println!("Skipped (empty):    {}", stats.skipped_empty);
    println!("Errors:             {}", stats.errors);
    println!();

    if stats.imported > 0 {
        println!("Migration complete!");
    } else {
        return Err("No quotes were imported. Check the dump file format.".to_string());
    }

    Ok(())
}

use clap::Parser;
use diesel::insert_into;
use diesel::prelude::*;
use diesel::sqlite::SqliteConnection;
use diesel::table;
use diesel_migrations::{embed_migrations, EmbeddedMigrations, MigrationHarness};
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

#[derive(Debug, Queryable)]
pub struct SeenUser {
    pub server_addr: String,
    pub channel: String,
    pub nick: String,
    pub message: String,
    pub time: String,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = seen_users)]
pub struct NewSeenUser<'a> {
    pub server_addr: &'a str,
    pub channel: &'a str,
    pub nick: &'a str,
    pub message: &'a str,
    pub time: &'a str,
}

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!();

#[derive(Parser, Debug)]
#[command(name = "migrate_seen_channels")]
#[command(author, version, about, long_about = None)]
struct Args {
    #[arg(short, long)]
    #[arg(default_value = "enju.db")]
    database: PathBuf,

    #[arg(short, long, value_name = "SERVER_ADDR")]
    server_addr: String,

    #[arg(long, value_name = "SOURCE_CHANNEL")]
    source: String,

    #[arg(long, value_name = "TARGET_CHANNEL")]
    target: String,

    #[arg(long)]
    #[arg(default_value = "1000")]
    batch_size: usize,

    #[arg(long)]
    dry_run: bool,
}

fn establish_connection(database_path: &PathBuf) -> Result<SqliteConnection, String> {
    let mut conn = SqliteConnection::establish(&database_path.to_string_lossy())
        .map_err(|e| format!("Failed to connect to database: {}", e))?;

    conn.run_pending_migrations(MIGRATIONS)
        .map_err(|e| format!("Failed to run migrations: {}", e))?;

    Ok(conn)
}

struct Stats {
    processed: usize,
    migrated: usize,
    skipped_exists: usize,
    errors: usize,
}

fn query_source_entries(
    conn: &mut SqliteConnection,
    server_addr: &str,
    source_channel: &str,
    batch_size: usize,
    offset: usize,
) -> Result<Vec<SeenUser>, String> {
    use diesel::sql_query;
    use diesel::sql_types::*;

    #[derive(Debug, QueryableByName)]
    struct RawSeenUser {
        #[diesel(sql_type = Text)]
        server_addr: String,
        #[diesel(sql_type = Text)]
        channel: String,
        #[diesel(sql_type = Text)]
        nick: String,
        #[diesel(sql_type = Text)]
        message: String,
        #[diesel(sql_type = Text)]
        time: String,
    }

    let query = format!(
        "SELECT server_addr, channel, nick, message, time
         FROM seen_users
         WHERE server_addr = $1 AND channel = $2
         ORDER BY nick
         LIMIT {} OFFSET {}",
        batch_size, offset
    );

    let entries: Vec<RawSeenUser> = sql_query(query)
        .bind::<Text, _>(server_addr)
        .bind::<Text, _>(source_channel)
        .load(conn)
        .map_err(|e| format!("Failed to query source entries: {}", e))?;

    Ok(entries
        .into_iter()
        .map(|e| SeenUser {
            server_addr: e.server_addr,
            channel: e.channel,
            nick: e.nick,
            message: e.message,
            time: e.time,
        })
        .collect())
}

fn migrate_batch(
    conn: &mut SqliteConnection,
    target_channel: &str,
    entries: &[SeenUser],
    stats: &mut Stats,
) -> Result<(), String> {
    let mut migrated_in_batch = 0;
    let mut skipped_in_batch = 0;

    for entry in entries {
        let new_seen = NewSeenUser {
            server_addr: &entry.server_addr,
            channel: target_channel,
            nick: &entry.nick,
            message: &entry.message,
            time: &entry.time,
        };

        let result = insert_into(seen_users::table)
            .values(&new_seen)
            .execute(conn);

        match result {
            Ok(_) => {
                migrated_in_batch += 1;
            }
            Err(diesel::result::Error::DatabaseError(
                diesel::result::DatabaseErrorKind::UniqueViolation,
                _,
            )) => {
                skipped_in_batch += 1;
            }
            Err(e) => {
                return Err(format!("Failed to insert entry for {}: {}", entry.nick, e));
            }
        }
    }

    stats.processed += entries.len();
    stats.migrated += migrated_in_batch;
    stats.skipped_exists += skipped_in_batch;

    println!(
        "Batch complete: Migrated {}, Skipped {}",
        migrated_in_batch, skipped_in_batch
    );

    Ok(())
}

fn main() -> Result<(), String> {
    let args = Args::parse();

    println!("Seen Channel Migration Tool");
    if args.dry_run {
        println!("(DRY RUN - no changes will be made)");
    }
    println!("==============================");
    println!();
    println!("Database: {:?}", args.database);
    println!("Server address: {}", args.server_addr);
    println!("Source channel: {}", args.source);
    println!("Target channel: {}", args.target);
    println!("Batch size: {}", args.batch_size);
    println!();

    let mut conn = if args.dry_run {
        None
    } else {
        Some(establish_connection(&args.database)?)
    };

    let mut stats = Stats {
        processed: 0,
        migrated: 0,
        skipped_exists: 0,
        errors: 0,
    };

    let mut offset = 0;
    let mut batch_num = 0;

    loop {
        let entries = if let Some(ref mut conn) = conn {
            query_source_entries(
                conn,
                &args.server_addr,
                &args.source,
                args.batch_size,
                offset,
            )?
        } else {
            let mut temp_conn = establish_connection(&args.database)?;
            let entries = query_source_entries(
                &mut temp_conn,
                &args.server_addr,
                &args.source,
                args.batch_size,
                offset,
            )?;
            drop(temp_conn);
            entries
        };

        if entries.is_empty() {
            break;
        }

        batch_num += 1;
        println!(
            "Batch {}: Processing {} entries...",
            batch_num,
            entries.len()
        );

        if args.dry_run {
            let mut temp_conn = establish_connection(&args.database)?;

            for entry in &entries {
                let new_seen = NewSeenUser {
                    server_addr: &entry.server_addr,
                    channel: &args.target,
                    nick: &entry.nick,
                    message: &entry.message,
                    time: &entry.time,
                };

                match insert_into(seen_users::table)
                    .values(&new_seen)
                    .execute(&mut temp_conn)
                {
                    Ok(_) => {
                        stats.migrated += 1;
                    }
                    Err(diesel::result::Error::DatabaseError(
                        diesel::result::DatabaseErrorKind::UniqueViolation,
                        _,
                    )) => {
                        stats.skipped_exists += 1;
                    }
                    Err(_) => {
                        stats.errors += 1;
                    }
                }
            }

            stats.processed += entries.len();
            println!(
                "Batch {}: Would migrate {} entries...",
                batch_num,
                entries.len()
            );
        } else {
            migrate_batch(conn.as_mut().unwrap(), &args.target, &entries, &mut stats)?;
        }

        offset += args.batch_size;
    }

    println!();
    println!("Migration Statistics:");
    println!("=====================");
    println!("Entries processed:      {}", stats.processed);
    println!("Entries migrated:       {}", stats.migrated);
    println!("Skipped (exists):       {}", stats.skipped_exists);
    println!("Errors:                 {}", stats.errors);
    println!();

    if args.dry_run {
        println!("No changes made (dry run mode).");
    } else {
        println!("Migration complete!");
    }

    Ok(())
}

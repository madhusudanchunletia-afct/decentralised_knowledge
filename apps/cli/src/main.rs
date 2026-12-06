use std::io::Write as _;
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use oc::{now_ms, AppConfig};
use oc_knowledge::{Identity, Kind};
use oc_librarian::format_time;

/// A consent-first knowledge layer for open chat communities.
#[derive(Parser)]
#[command(name = "oc", version)]
struct Cli {
    /// Configuration file.
    #[arg(short, long, global = true, default_value = "oc.toml")]
    config: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Connect to IRC and run the librarian bot.
    Run,
    /// Search stored history from the command line.
    Search {
        /// Words to look for.
        query: Vec<String>,
        /// Limit to one channel.
        #[arg(long)]
        channel: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Show this many messages either side of each match.
        #[arg(long, default_value_t = 0)]
        context: usize,
    },
    /// Write stored messages as JSON Lines to standard output.
    Export {
        #[arg(long)]
        channel: Option<String>,
    },
    /// Delete everything stored for one person.
    Forget {
        /// Services account name.
        #[arg(long, conflicts_with = "nick", required_unless_present = "nick")]
        account: Option<String>,
        /// Nickname, for messages sent while not logged in.
        #[arg(long)]
        nick: Option<String>,
    },
    /// Delete everything stored for a channel.
    PurgeChannel { channel: String },
    /// Show what is stored.
    Stats,
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let cfg = AppConfig::load(&cli.config)?;

    match cli.command {
        Command::Run => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(oc::run(&cfg))?,
        Command::Search { query, channel, limit, context } => {
            let store = cfg.open_store()?;
            let channel = channel.map(|c| c.to_ascii_lowercase());
            let hits = store.search(&cfg.network, channel.as_deref(), &query.join(" "), limit)?;
            if hits.is_empty() {
                println!("No stored messages match.");
            }
            for hit in hits {
                let rows = if context > 0 {
                    store.context(hit.stored.id, context, context)?
                } else {
                    vec![hit.stored.clone()]
                };
                for row in rows {
                    let m = &row.message;
                    let mark = if row.id == hit.stored.id { ">" } else { " " };
                    let (open, close) = match m.kind {
                        Kind::Message => ("<", ">"),
                        Kind::Action => ("* ", ""),
                    };
                    println!(
                        "{mark} {} [{}] {open}{}{close} {}",
                        m.channel,
                        format_time(m.ts_ms),
                        m.nick,
                        m.text
                    );
                }
                if context > 0 {
                    println!();
                }
            }
        }
        Command::Export { channel } => {
            let store = cfg.open_store()?;
            let channel = channel.map(|c| c.to_ascii_lowercase());
            let mut out = std::io::stdout().lock();
            let n = store.export(Some(&cfg.network), channel.as_deref(), &mut out)?;
            out.flush()?;
            eprintln!("exported {n} message(s)");
        }
        Command::Forget { account, nick } => {
            let who = match (account, nick) {
                (Some(a), _) => Identity::new("", Some(&a)),
                (None, Some(n)) => Identity::new(&n, None),
                (None, None) => unreachable!("clap requires one of them"),
            };
            let n = cfg.open_store()?.forget(&cfg.network, &who, now_ms())?;
            println!("deleted {n} message(s)");
        }
        Command::PurgeChannel { channel } => {
            let n = cfg.open_store()?.purge_channel(
                &cfg.network,
                &channel.to_ascii_lowercase(),
                now_ms(),
            )?;
            println!("deleted {n} message(s)");
        }
        Command::Stats => {
            let stats = cfg.open_store()?.stats()?;
            if stats.is_empty() {
                println!("Nothing is stored.");
            }
            for s in stats {
                println!(
                    "{} {}: {} message(s), {} to {}",
                    s.network,
                    s.channel,
                    s.messages,
                    format_time(s.oldest_ms),
                    format_time(s.newest_ms)
                );
            }
        }
    }
    Ok(())
}

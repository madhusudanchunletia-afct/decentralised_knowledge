use std::path::{Path, PathBuf};

use anyhow::Context as _;
use clap::{Parser, Subcommand};
use galadriel::card::Draft;
use galadriel::score::{matches, score, Key, Report};
use galadriel::transcript::Transcript;
use galadriel::{draft, gemini};

/// Turn a group chat into knowledge cards.
#[derive(Parser)]
#[command(name = "galadriel", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the exact instructions and chat text given to the drafting model.
    Prompt { transcript: PathBuf },
    /// Draft cards from a transcript with Gemini.
    Draft {
        transcript: PathBuf,
        /// Gemini model name.
        #[arg(long)]
        model: String,
        /// Where to write the grounded draft.
        #[arg(short, long)]
        out: PathBuf,
    },
    /// Check a raw model reply against its transcript and write the grounded draft.
    Ground {
        transcript: PathBuf,
        /// File holding the model's reply.
        reply: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
    },
    /// Score a grounded draft against a simulation's answer key.
    Score { draft: PathBuf, key: PathBuf },
    /// Check that a simulation's answer key is consistent with its transcript.
    Check { sim: PathBuf },
    /// Run the Google Chat app: receive events and draft cards on a schedule.
    Serve {
        #[arg(short, long, default_value = "galadriel.toml")]
        config: PathBuf,
    },
    /// Check each Google and Gemini credential in turn and say what fails.
    Doctor {
        #[arg(short, long, default_value = "galadriel.toml")]
        config: PathBuf,
    },
    /// Score every simulation in a directory. Drafts are read from
    /// <drafts>/<simulation name>.json.
    Eval {
        sims: PathBuf,
        #[arg(long)]
        drafts: PathBuf,
    },
}

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_writer(std::io::stderr).init();
    match Cli::parse().command {
        Command::Prompt { transcript } => {
            let t = Transcript::load(&transcript)?;
            println!("{}\n\n{}", draft::SYSTEM, draft::user_prompt(&t));
        }
        Command::Draft { transcript, model, out } => {
            let t = Transcript::load(&transcript)?;
            let reply = gemini::draft(&model, &t)?;
            write_draft(&out, &draft::ground(draft::parse(&reply)?, &t))?;
        }
        Command::Ground { transcript, reply, out } => {
            let t = Transcript::load(&transcript)?;
            let reply = std::fs::read_to_string(&reply)
                .with_context(|| format!("reading {}", reply.display()))?;
            write_draft(&out, &draft::ground(draft::parse(&reply)?, &t))?;
        }
        Command::Score { draft, key } => {
            let report = score(&read_draft(&draft)?, &Key::load(&key)?);
            print_detail(&report);
        }
        Command::Check { sim } => check(&sim)?,
        Command::Serve { config } => galadriel::serve::serve(&config)?,
        Command::Doctor { config } => galadriel::serve::doctor(&config)?,
        Command::Eval { sims, drafts } => eval(&sims, &drafts)?,
    }
    Ok(())
}

fn read_draft(path: &Path) -> anyhow::Result<Draft> {
    let raw =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_json::from_str(&raw).with_context(|| format!("parsing {}", path.display()))
}

fn write_draft(path: &Path, d: &Draft) -> anyhow::Result<()> {
    std::fs::write(path, serde_json::to_string_pretty(d)? + "\n")
        .with_context(|| format!("writing {}", path.display()))?;
    eprintln!(
        "{}: {} card(s), {} gap(s), {} dropped by grounding",
        path.display(),
        d.cards.len(),
        d.gaps.len(),
        d.dropped.len()
    );
    for x in &d.dropped {
        eprintln!("  dropped \"{}\": {}", x.question, x.reason);
    }
    Ok(())
}

fn print_detail(r: &Report) {
    println!("facts recovered   {}/{}", r.recovered, r.facts);
    println!("  correctly cited {}/{}", r.well_sourced, r.recovered);
    println!("stale cards       {} (of {} traps)", r.tripped.len(), r.traps);
    println!("gaps found        {}/{}", r.gaps_found, r.gaps);
    println!("cards             {} kept, {} dropped by grounding", r.cards, r.dropped);
    println!("unmatched cards   {}", r.unmatched.len());
    for m in &r.missed {
        println!("  missed    {m}");
    }
    for t in &r.tripped {
        println!("  stale     {t}");
    }
    for u in &r.unmatched {
        println!("  unmatched {u}");
    }
}

fn sim_dirs(sims: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(sims)
        .with_context(|| format!("reading {}", sims.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.join("transcript.json").is_file() && p.join("key.json").is_file())
        .collect();
    dirs.sort();
    Ok(dirs)
}

fn eval(sims: &Path, drafts: &Path) -> anyhow::Result<()> {
    println!(
        "{:<16} {:>9} {:>7} {:>6} {:>6} {:>6} {:>8} {:>10}",
        "simulation", "recovered", "cited", "stale", "gaps", "cards", "dropped", "unmatched"
    );
    for dir in sim_dirs(sims)? {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
        let path = drafts.join(format!("{name}.json"));
        if !path.is_file() {
            println!("{name:<16} no draft at {}", path.display());
            continue;
        }
        let r = score(&read_draft(&path)?, &Key::load(&dir.join("key.json"))?);
        println!(
            "{:<16} {:>9} {:>7} {:>6} {:>6} {:>6} {:>8} {:>10}",
            name,
            format!("{}/{}", r.recovered, r.facts),
            format!("{}/{}", r.well_sourced, r.recovered),
            r.tripped.len(),
            format!("{}/{}", r.gaps_found, r.gaps),
            r.cards,
            r.dropped,
            r.unmatched.len()
        );
    }
    Ok(())
}

/// A simulation is only a fair test if its key is true of its transcript.
fn check(sim: &Path) -> anyhow::Result<()> {
    let t = Transcript::load(&sim.join("transcript.json"))?;
    let key = Key::load(&sim.join("key.json"))?;
    let by_id = t.by_id();
    let mut problems = Vec::new();

    if !t.messages.windows(2).all(|w| w[0].ts <= w[1].ts) {
        problems.push("messages are not in time order".to_string());
    }
    let text_of = |ids: &[String]| -> String {
        ids.iter()
            .filter_map(|id| by_id.get(id.as_str()))
            .map(|m| {
                let links: Vec<String> =
                    m.links.iter().map(|l| format!("{} {}", l.title, l.url)).collect();
                format!("{} {}", m.text, links.join(" "))
            })
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    let all_ids: Vec<String> = t.messages.iter().map(|m| m.id.clone()).collect();
    let whole = text_of(&all_ids);

    for f in &key.facts {
        if f.sources.is_empty() {
            problems.push(format!("{}: no sources", f.id));
        }
        for s in &f.sources {
            if !by_id.contains_key(s.as_str()) {
                problems.push(format!("{}: source {s} is not in the transcript", f.id));
            }
        }
        if !f.must_contain.is_empty() && !matches(&whole, &f.must_contain) {
            problems.push(format!("{}: must_contain terms never appear in the chat", f.id));
        }
        if let Some(url) = &f.url {
            let shared = t.messages.iter().any(|m| m.links.iter().any(|l| &l.url == url));
            if !shared {
                problems.push(format!("{}: link {url} is never shared", f.id));
            }
        } else if f.must_contain.is_empty() {
            problems.push(format!("{}: nothing to match on", f.id));
        }
    }
    for tr in &key.traps {
        if !matches(&whole, &tr.stale) {
            problems.push(format!("{}: stale terms never appear in the chat", tr.id));
        }
        if !tr.current.is_empty() && !matches(&whole, &tr.current) {
            problems.push(format!("{}: current terms never appear in the chat", tr.id));
        }
    }
    for g in &key.gaps {
        if g.must_contain.is_empty() {
            problems.push(format!("{}: nothing to match on", g.id));
        }
    }

    println!(
        "{}: {} messages, {} people, {} facts, {} traps, {} gaps",
        sim.display(),
        t.messages.len(),
        t.messages.iter().map(|m| m.author.as_str()).collect::<std::collections::HashSet<_>>().len(),
        key.facts.len(),
        key.traps.len(),
        key.gaps.len()
    );
    if problems.is_empty() {
        println!("  consistent");
        Ok(())
    } else {
        for p in &problems {
            println!("  problem: {p}");
        }
        anyhow::bail!("{} problem(s) in {}", problems.len(), sim.display())
    }
}

//! Fathom: system monitor service for the GNOME Shell extension, and a command line to look at the same numbers.

mod bus;
mod station;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::{Args, Parser, Subcommand};
use fathom_core::{Engine, Options, Roots};

#[derive(Parser)]
#[command(name = "fathom", version, about = "System monitor service and command line")]
struct Cli {
    #[command(flatten)]
    machine: Machine,
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct Machine {
    /// Read this directory instead of /proc (for tests)
    #[arg(long, env = "FATHOM_PROC", default_value = "/proc", hide = true)]
    proc: PathBuf,
    /// Read this directory instead of /sys (for tests)
    #[arg(long, env = "FATHOM_SYS", default_value = "/sys", hide = true)]
    sys: PathBuf,
}

#[derive(Subcommand)]
enum Command {
    /// Run the D-Bus service (started on demand, there is no need to call this)
    Run,
    /// Print the metrics of this machine without the service
    Snapshot {
        /// Only ids that contain one of these words
        filter: Vec<String>,
        /// Also print metrics without a value
        #[arg(long)]
        all: bool,
    },
}

fn main() -> anyhow::Result<()> {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    // The journal adds the time itself.
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).without_time().init();
    let cli = Cli::parse();
    let engine = Engine::new(Options { roots: Roots { proc: cli.machine.proc, sys: cli.machine.sys } });
    match cli.command {
        Command::Run => run(engine),
        Command::Snapshot { filter, all } => {
            snapshot(engine, &filter, all);
            Ok(())
        }
    }
}

fn run(engine: Engine) -> anyhow::Result<()> {
    let (calls, queue) = std::sync::mpsc::channel();
    let (events, outbox) = tokio::sync::mpsc::unbounded_channel();
    std::thread::Builder::new()
        .name("fathom-station".into())
        .spawn(move || station::Station::new(engine).run(&queue, &events))
        .context("cannot start the reading thread")?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let result = runtime.block_on(bus::serve(calls, outbox));
    // A read that hangs in the kernel must not keep the process.
    runtime.shutdown_background();
    result
}

fn snapshot(mut engine: Engine, filter: &[String], all: bool) {
    engine.rescan(Instant::now(), true);
    let metrics: Vec<_> = engine
        .catalog()
        .into_iter()
        .filter(|m| filter.is_empty() || filter.iter().any(|word| m.id.contains(word.as_str())))
        .collect();
    for pause in [0, 500] {
        std::thread::sleep(Duration::from_millis(pause));
        engine.sample(Instant::now(), metrics.iter().map(|m| m.id.as_str()));
    }
    let mut groups: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for metric in &metrics {
        let value = engine.value(&metric.id);
        if all || !value.is_nan() {
            let name = [metric.device.as_str(), metric.label.as_str()].join(" ");
            let line =
                format!("{:<44} {value:>18.3} {:<13} {}", metric.id, metric.kind.as_str(), name.trim());
            groups.entry(metric.group.as_str()).or_default().push(line);
        }
    }
    for (group, lines) in groups {
        println!("[{group}]\n{}\n", lines.join("\n"));
    }
    if filter.is_empty() {
        for (key, value) in engine.info() {
            println!("{key}: {value}");
        }
    }
    for unit in engine.slow() {
        println!("no answer in time: {unit}");
    }
}

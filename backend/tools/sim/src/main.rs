//! mtm-sim: mock webhook simulator + verifier for the POC tests (T01, T07, T02-T04...).
//!
//!   mtm-sim send   --count 1000 --rate 100            send messages, record which IDs got HTTP 200
//!   mtm-sim listen --run <id> --seconds 30           count WebSocket events + realtime latency
//!   mtm-sim verify --run <id>                        compare accepted IDs with PostgreSQL
//!   mtm-sim stages --run <id>                        latency of each pipeline stage (enqueue ... websocket)
//!
//! Each run writes `runs/<run>/accepted.txt` (one message id per line, every id that got a 200).
//! Verification compares SETS of IDs, not just row counts.

mod send;
mod verify;
mod listen;
mod stages;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "mtm-sim")]
struct Cli {
    /// API base URL.
    #[arg(long, global = true, default_value = "http://127.0.0.1:3001")]
    api: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Send mock webhooks at a constant arrival rate.
    Send(send::SendArgs),
    /// Listen on the WebSocket and measure realtime delivery for a run.
    Listen(listen::ListenArgs),
    /// Wait for the pipeline to drain, then check the database against accepted IDs.
    Verify(verify::VerifyArgs),
    /// Latency breakdown per pipeline stage for a run (needs listen's ws.csv for the WebSocket stage).
    Stages(stages::StagesArgs),
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Send(args) => send::run(&cli.api, args).await,
        Cmd::Listen(args) => listen::run(&cli.api, args).await,
        Cmd::Verify(args) => verify::run(args).await,
        Cmd::Stages(args) => stages::run(args).await,
    }
}

/// Default run id: `r` + local time, e.g. r20261208-143501.
pub fn new_run_id() -> String {
    chrono::Local::now().format("r%Y%m%d-%H%M%S").to_string()
}

pub fn run_dir(run: &str) -> std::path::PathBuf {
    std::path::Path::new("runs").join(run)
}

pub fn percentile(sorted_ms: &[f64], q: f64) -> f64 {
    if sorted_ms.is_empty() {
        return f64::NAN;
    }
    let idx = ((sorted_ms.len() as f64 - 1.0) * q).round() as usize;
    sorted_ms[idx.min(sorted_ms.len() - 1)]
}

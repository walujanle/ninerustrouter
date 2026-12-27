//! ninerustrouter command-line entry point.
//!
//! The launcher behaviours live here: kill whatever holds the port, restart on
//! crash, and poll readiness. `docs/RUNTIME.md` has the details.
//!
//! `start` also carries the launcher's interface menu: the server runs on a
//! background thread while the main thread shows `Choose Interface`, opens the
//! dashboard, or hands the terminal to the interactive terminal UI.

mod backup;
mod cli;
mod host;
mod launcher;
mod mem_report;

use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::{Args, Parser, Subcommand};
use router_db::{Db, Paths};
use router_server::state::{AppState, local_destination, resolve_port};

/// mimalloc returns freed pages to the OS instead of holding them in per-thread
/// arenas, which keeps the Rust heap from ratcheting up under a burst. It backs
/// Rust allocations only: the `override` feature is off, so the C heap the
/// bundled SQLite uses stays with the platform allocator, which is why
/// `router_server::reclaim` trims that heap separately. The release matrix builds
/// all six targets, so one mimalloc cannot build fails there rather than
/// silently falling back.
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Worker threads a server runtime uses: enough for the blocking SQLite calls
/// and the stream fan-out, without one thread per core on a 32-core box.
const MIN_WORKER_THREADS: usize = 4;
const MAX_WORKER_THREADS: usize = 8;

/// Stack size for each runtime thread.
///
/// Tokio passes this straight to `std::thread`, which uses 2 MiB when it is
/// unset on both Unix and Windows, so pinning it does not change the platform
/// default. It is pinned anyway so the ceiling is a property of this program
/// rather than of the toolchain, and raised above the default because the chat
/// pipeline recurses over client-supplied JSON (tool schemas, usage envelopes,
/// session hints). The recursion that actually overflowed was a combo listing
/// itself, which is now rejected by name in `handlers::chat`; this size is
/// headroom for the JSON walkers, not the fix for that bug.
const RUNTIME_STACK_SIZE: usize = 8 * 1024 * 1024;
/// Blocking threads: the SQLite pool is 4, plus the checkpoint task and the
/// schedulers. 512 (the tokio default) is a thread-per-request ceiling nobody
/// wants on a small host.
const MAX_BLOCKING_THREADS: usize = 32;

/// The server runtime, sized to the box instead of tokio's defaults.
fn server_runtime() -> std::io::Result<tokio::runtime::Runtime> {
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(MIN_WORKER_THREADS)
        .clamp(MIN_WORKER_THREADS, MAX_WORKER_THREADS);
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .max_blocking_threads(MAX_BLOCKING_THREADS)
        .thread_stack_size(RUNTIME_STACK_SIZE)
        .enable_all()
        .build()
}

#[derive(Parser)]
#[command(
    name = "ninerustrouter",
    version,
    args_conflicts_with_subcommands = true,
    about = "Local AI routing gateway plus dashboard, on the shared SQLite database"
)]
struct Cli {
    #[command(flatten)]
    listen: ListenArgs,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Args)]
struct ListenArgs {
    /// Port to run the server (default: 20129).
    #[arg(short, long)]
    port: Option<u16>,
    /// IP or interface (wlan0, en0, "Wi-Fi") to serve alongside 127.0.0.1.
    #[arg(short = 'H', long)]
    host: Option<String>,
}

#[derive(Subcommand)]
enum Command {
    /// Run in the foreground until interrupted.
    Serve(ListenArgs),
    /// Kill whatever holds the port, then run, restarting on crash (default).
    Start(ListenArgs),
    /// List local interface names and addresses, preferred address first.
    Interfaces,
    /// Print the selected local IP without starting the server.
    ResolveHost { host: Option<String> },
    /// Kill the process holding the port.
    Stop {
        /// Port the server runs on (default: 20129).
        #[arg(short, long)]
        port: Option<u16>,
    },
    /// Save a full dashboard-compatible JSON backup.
    Backup,
    /// Report the running version.
    UpdateCheck,
}

fn main() -> ExitCode {
    // Before anything allocates: mimalloc sizes its arena on the first
    // allocation that needs one, and the option has no effect afterwards.
    // `router_server::reclaim::tune_allocator` documents why the arena is
    // disabled; this is the earliest point it can run.
    router_server::reclaim::tune_allocator();
    let cli = Cli::parse();
    let command = cli.command.unwrap_or(Command::Start(cli.listen));
    // The terminal UI draws on the terminal, so logs may go there only when it
    // is not running.
    init_tracing(match command {
        Command::Serve(_) => true,
        Command::Start(_) => !cli::term::interactive(),
        _ => false,
    });
    match run(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("ninerustrouter: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command) -> anyhow::Result<()> {
    match command {
        Command::Interfaces => host::list(),
        Command::ResolveHost { host } => {
            println!("{}", host::checked(host.as_deref())?);
            Ok(())
        }
        Command::Serve(args) => {
            let ip = host::resolve(args.host.as_deref())?;
            let addr = SocketAddr::new(ip, args.port.unwrap_or_else(resolve_port));
            mem_report::spawn_if_enabled();
            server_runtime()?.block_on(serve_once(addr))
        }
        Command::Start(args) => {
            let ip = host::checked(args.host.as_deref())?;
            let port = args.port.unwrap_or_else(resolve_port);
            anyhow::ensure!(port != 0, "start requires a nonzero port");
            let addr = SocketAddr::new(ip, port);
            let local = local_destination(addr);
            mem_report::spawn_if_enabled();
            launcher::kill_port_holder(port);

            let server = std::thread::spawn(move || {
                launcher::supervise(|| server_runtime()?.block_on(serve_once(addr)))
            });

            if !cli::term::interactive() {
                return server.join().unwrap_or(Ok(()));
            }

            wait_ready(local)?;
            let token = cli_token()?;
            loop {
                match cli::interface::choose(local, router_server::APP_VERSION) {
                    cli::interface::Interface::Web => cli::interface::open_dashboard(local),
                    cli::interface::Interface::Terminal => cli::tui::start(local, token.clone())?,
                    // The server lives on a thread inside this process, so a
                    // normal return would leave it running; the launcher's Exit
                    // ends the process.
                    cli::interface::Interface::Exit => std::process::exit(0),
                }
            }
        }
        Command::Stop { port } => {
            let port = port.unwrap_or_else(resolve_port);
            if launcher::kill_port_holder(port) {
                println!("stopped the process on port {port}");
            } else {
                println!("nothing was listening on port {port}");
            }
            Ok(())
        }
        Command::Backup => backup::run(),
        Command::UpdateCheck => {
            println!("ninerustrouter {}", router_server::APP_VERSION);
            println!("update:  https://github.com/walujanle/ninerustrouter/releases/latest");
            Ok(())
        }
    }
}

/// The `x-9r-cli-token` the TUI sends: the machine id under the CLI salt, the
/// same value `AppState::cli_token()` hands the guard. Derived in-process, so
/// the terminal UI never has to log in.
fn cli_token() -> anyhow::Result<String> {
    let paths = Paths::from_env();
    paths.ensure_dirs()?;
    Ok(router_db::identity::consistent_machine_id(
        &paths,
        Some(router_db::identity::CLI_AUTH_SALT),
    )?)
}

/// Poll until the server accepts a TCP connection, or `timeout` elapses.
fn wait_ready(addr: SocketAddr) -> anyhow::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    anyhow::bail!("server did not start on {addr} within 15 seconds")
}

/// Open the shared database, migrate, and serve.
///
/// The order is load-bearing and copied from `docs/RUNTIME.md`: the DB has to
/// be ready and migrated before any scheduler starts, because the schedulers
/// read connections the moment they come up. The checkpoint timer is here
/// because it is pure DB hygiene.
async fn serve_once(addr: SocketAddr) -> anyhow::Result<()> {
    let paths = Paths::from_env();
    paths.ensure_dirs()?;

    let db = Db::open(&paths.data_file, router_db::driver::DEFAULT_POOL_SIZE)?;
    // `migrate_on_boot` also takes the pre-schema safety backup and prunes old
    // ones, so a schema change is always recoverable from `db/backups/`.
    db.with_conn(|conn| {
        router_db::migrations::migrate_on_boot(conn, &paths, router_server::APP_VERSION)
    })?;
    db.spawn_checkpoint_task();
    // Hand freed pages back to the OS once the request streams have been idle a
    // while. Paired with the pool caps, this is what lets a burst's footprint
    // fall back instead of staying resident.
    router_server::reclaim::spawn();

    // The stored outbound proxy is applied at boot and on every settings write.
    // A failure to read the settings must not stop the server: the proxy stays
    // off and the next settings write applies it.
    if let Ok(settings) = db.with_conn(router_db::repos::settings::get_settings) {
        router_sse::executors::http::apply_outbound_proxy_settings(&settings);
    }

    // Startup: drop null optional fields and empty `providerSpecificData` left
    // behind by older rows. Best-effort, like the proxy read above.
    if let Err(error) =
        db.write(|tx| router_db::repos::connections::cleanup_provider_connections(tx))
    {
        tracing::warn!("[startup] connection cleanup failed (continuing): {error}");
    }

    let state = AppState::new(db, paths)?;

    // The schedulers, started once the DB is ready and before the
    // listener binds (`docs/RUNTIME.md`, startup order).
    router_server::services::schedulers::start_all(state.clone()).await;

    router_server::serve(state, addr).await?;
    Ok(())
}

/// Install the Console page's capture layer, plus stderr for a headless server
/// so a service manager keeps its logs.
///
/// The page's filter is pinned to the app targets at info+ rather than derived
/// from `RUST_LOG`, so the page is never mysteriously blank. `RUST_LOG` only
/// changes what stderr shows.
fn init_tracing(headless: bool) {
    use router_server::services::console_log::ConsoleLogLayer;
    use std::io::IsTerminal;
    use tracing_subscriber::EnvFilter;
    // `with_filter` is a `Layer` method; the trait has to be in scope.
    use tracing_subscriber::layer::{Layer, SubscriberExt};
    use tracing_subscriber::util::SubscriberInitExt;

    const DEFAULT_TARGETS: &str =
        "ninerustrouter=info,router_server=info,router_db=info,router_sse=info";

    let stderr = headless.then(|| {
        tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_ansi(std::io::stderr().is_terminal())
            .with_filter(
                EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| EnvFilter::new(DEFAULT_TARGETS)),
            )
    });
    let _ = tracing_subscriber::registry()
        .with(ConsoleLogLayer.with_filter(EnvFilter::new(DEFAULT_TARGETS)))
        .with(stderr)
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_and_port_are_available_on_both_commands_and_default_start() {
        for args in [
            vec!["nrr", "--host", "Wi-Fi 2", "-p", "20128"],
            vec!["nrr", "start", "-H", "Wi-Fi 2", "--port=20128"],
            vec!["nrr", "serve", "--host=Wi-Fi 2", "-p", "20128"],
        ] {
            let cli = Cli::try_parse_from(args).unwrap();
            let listen = match cli.command {
                Some(Command::Serve(options) | Command::Start(options)) => options,
                None => cli.listen,
                _ => panic!("expected a listener"),
            };
            assert_eq!(listen.host.as_deref(), Some("Wi-Fi 2"));
            assert_eq!(listen.port, Some(20128));
        }
        assert!(Cli::try_parse_from(["nrr", "--host"]).is_err());
        assert!(Cli::try_parse_from(["nrr", "--host", "wlan0", "stop"]).is_err());
    }
}

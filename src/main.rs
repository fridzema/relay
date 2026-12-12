use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use relay::backup;
use relay::{api, engine::Workflow, platform::*, store::Store};
use serde_json::json;
use std::{fs, path::PathBuf};
use tokio_util::sync::CancellationToken;
#[derive(Parser)]
#[command(version, about = "Relay • Watch. Process. Deliver.")]
struct Cli {
    #[arg(long, env = "RELAY_DATA", default_value = "relay-data", global = true)]
    data: PathBuf,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// Serve the API, web app and queue
    Serve {
        #[arg(long, env = "RELAY_BIND", default_value = "127.0.0.1:8787")]
        bind: std::net::SocketAddr,
    },
    /// Check database integrity and disk capacity
    Doctor,
    /// Count artifacts of completed jobs older than DAYS. --apply permanently deletes their bytes.
    Prune {
        days: u32,
        #[arg(long)]
        apply: bool,
    },
    Version,
    #[command(subcommand)]
    Workflow(Flow),
    #[command(subcommand)]
    Jobs(Jobs),
    #[command(subcommand)]
    Backup(Backup),
    #[command(subcommand)]
    Config(Config),
}
#[derive(Subcommand)]
enum Config {
    Validate,
}
#[derive(Subcommand)]
enum Flow {
    List,
    Validate {
        file: PathBuf,
    },
    /// Validate and publish a new workflow
    Import {
        file: PathBuf,
    },
    Export {
        id: String,
    },
    /// Durably enqueue a file for the next server run
    Run {
        id: String,
        file: PathBuf,
    },
}
#[derive(Subcommand)]
enum Jobs {
    List,
    Inspect { id: String },
    Retry { id: String },
    Cancel { id: String },
}
#[derive(Subcommand)]
enum Backup {
    Create { directory: PathBuf },
    Restore { directory: PathBuf },
}
fn read(file: &PathBuf) -> Result<Workflow> {
    ensure!(
        fs::metadata(file)?.len() <= 1048576,
        "Workflow exceeds 1 MiB"
    );
    let w: Workflow = serde_yaml_ng::from_slice(&fs::read(file)?)?;
    w.validate()?;
    Ok(w)
}
async fn signal() {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("signal handler");
        tokio::select! {_=term.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::INFO)
        .init();
    let Cli { data, command } = Cli::parse();
    relay::endpoints::configure()?;
    match &command {
        Command::Version => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        Command::Workflow(Flow::Validate { file }) => {
            read(file)?;
            println!("Valid");
            return Ok(());
        }
        Command::Backup(Backup::Restore { directory }) => {
            return backup::restore(directory, &data).await;
        }
        _ => {}
    }
    fs::create_dir_all(&data)?;
    let lock = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join(".lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock).context("Stop Relay before offline maintenance")?;
    let s = Store::open(data).await?;
    let result = match command {
        Command::Serve {bind} => return serve(s,bind).await,
        Command::Doctor | Command::Config(_) => {
            let check:String=sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&s.db).await?;
            ensure!(check=="ok","Database corruption");
            stats(&s).await?
        }
        Command::Prune { days,apply }=>{
            let count=s.prune(days,apply).await?;
            json!({"eligible":count,"applied":apply})
        }
        Command::Workflow(flow)=>workflow(&s,flow).await?,
        Command::Jobs(j)=>match j{
            Jobs::List=>rows(&s,"SELECT id,workflow,version,status,attempt,error FROM jobs ORDER BY rowid DESC LIMIT 100",None).await?,
            Jobs::Inspect{id}=>inspect(&s,&id).await?,
            Jobs::Retry{id}=>{
                s.action(&id,"retry").await?;
                json!({"id":id})
            }
            Jobs::Cancel{id}=>{
                s.action(&id,"cancel").await?;
                json!({"id":id})
            }
        },
        Command::Backup(Backup::Create{directory})=>{
            backup::create(&s,&directory).await?;
            json!({"backup":directory})
        }
        _=>unreachable!()
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}

async fn workflow(s: &Store, flow: Flow) -> Result<serde_json::Value> {
    match flow {
        Flow::List => rows(s, "SELECT id,name,published,paused FROM workflows", None).await,
        Flow::Import { file } => {
            let draft = save(s, None, &read(&file)?).await?;
            publish(s, draft["id"].as_str().context("Missing workflow ID")?).await
        }
        Flow::Export { id } => {
            let draft: String = sqlx::query_scalar("SELECT draft FROM workflows WHERE id=?")
                .bind(id)
                .fetch_one(&s.db)
                .await?;
            Ok(serde_json::from_str(&draft)?)
        }
        Flow::Run { id, file } => {
            let name = file
                .file_name()
                .and_then(|v| v.to_str())
                .context("Invalid filename")?;
            let job = s
                .ingest(&id, name, tokio::fs::File::open(&file).await?, None)
                .await?;
            Ok(json!({"id":job}))
        }
        Flow::Validate { .. } => unreachable!(),
    }
}

async fn serve(s: Store, bind: std::net::SocketAddr) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(bind).await?;
    tracing::info!(%bind,"Relay listening");
    let stop = CancellationToken::new();
    let worker = s.run(stop.clone());
    let http = async {
        let shutdown = stop.clone();
        let result = axum::serve(listener, api::router(s.clone()))
            .with_graceful_shutdown(async move {
                signal().await;
                shutdown.cancel()
            })
            .await;
        stop.cancel();
        result
    };
    tokio::join!(http, worker).0?;
    Ok(())
}

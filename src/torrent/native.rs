//! Native torrent client using librqbit
//!
//! This module provides a built-in BitTorrent client for downloading
//! magnet links without requiring an external torrent application.

use std::collections::BTreeSet;
use std::error::Error;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, DhtSessionConfig, ListOnlyResponse,
    ListenerOptions, PeerConnectionOptions, Session, SessionOptions,
};

use crate::config::{ProxyConfig, TorrentConfig};
use crate::events::{TorrentStall, TorrentStats};
use crate::optimization::Optimizer;
use crate::progress::create_progress_bar;
use crate::torrent::selection::{self, FileSelection, SeedLimits, SeedStop};
use crate::torrent::stall::{Limits, Reading, Watch};
use crate::torrent::{FileProgressCb, FilesCb, StatsCb, TorrentCallbacks, TorrentOptions};
use crate::utils::print;

// ============================================================================
// Types and Constants
// ============================================================================

type BoxError = Box<dyn Error + Send + Sync>;
type FileInfoList = Vec<(String, u64)>;

const METADATA_TIMEOUT_SECS: u64 = 120;
/// Ports tried, in order, when the user did not pick one. Every torrent has a
/// session of its own (and the macOS app a process per download), so the first
/// port is often taken by another download.
const DEFAULT_PORTS: std::ops::RangeInclusive<u16> = 6881..=6889;

/// The search for the file list of a magnet link starts again after each of
/// these. librqbit asks every peer only once per search, so one that was busy
/// or out of reach the first time would never be asked again, and it has no
/// time limit of its own: the download would stay at 0% for good.
const METADATA_ROUNDS: [Duration; 4] = [
    Duration::from_secs(30),
    Duration::from_secs(60),
    Duration::from_secs(90),
    Duration::from_secs(120),
];

const PROGRESS_UPDATE_INTERVAL_MS: u64 = 1000;
const PROGRESS_EMIT_THRESHOLD: f32 = 5.0;
/// Status while librqbit checks what is already on disk.
const CHECKING_STATUS: &str = "Checking files...";

/// librqbit 9 combines DHT enablement and persistence under one option. KGet
/// keeps its sessions ephemeral, while still honouring the user's DHT and port
/// settings for peer discovery.
fn dht_options(enabled: bool, port: Option<u16>) -> Option<DhtSessionConfig> {
    enabled.then(|| DhtSessionConfig {
        port,
        persistence: None,
        ..Default::default()
    })
}

/// Ports to try for incoming peers; 0 lets the system choose.
fn candidate_ports(configured: Option<u16>) -> Vec<u16> {
    match configured {
        Some(port) => vec![port],
        None => DEFAULT_PORTS.chain([0]).collect(),
    }
}

/// Whether both TCP (peers) and UDP (DHT) can use `port` right now, over IPv4
/// and, where there is one, IPv6.
fn port_is_free(port: u16) -> bool {
    let free = |addr: IpAddr| {
        std::net::TcpListener::bind((addr, port)).is_ok()
            && std::net::UdpSocket::bind((addr, port)).is_ok()
    };
    free(Ipv4Addr::UNSPECIFIED.into()) && (!has_ipv6() || free(Ipv6Addr::UNSPECIFIED.into()))
}

/// Whether this computer has IPv6: it can be turned off in the system.
fn has_ipv6() -> bool {
    std::net::TcpListener::bind((Ipv6Addr::UNSPECIFIED, 0)).is_ok()
}

/// Accept peers on `port` over IPv4 and IPv6 (one socket takes both).
fn listener(port: u16, upnp: bool) -> ListenerOptions {
    let any: IpAddr = if has_ipv6() {
        Ipv6Addr::UNSPECIFIED.into()
    } else {
        Ipv4Addr::UNSPECIFIED.into()
    };
    ListenerOptions {
        listen_addr: (any, port).into(),
        enable_upnp_port_forwarding: upnp,
        ..Default::default()
    }
}

/// A session on the first of `ports` that works, with the options `opts` gives
/// for it.
async fn session_on_free_port(
    dir: &std::path::Path,
    ports: &[u16],
    opts: impl Fn(u16) -> SessionOptions,
) -> Result<Arc<Session>, BoxError> {
    let mut last_error = None;
    for (i, &port) in ports.iter().enumerate() {
        // Another download may take the port between this check and the start
        // of the session, so a failure there also moves on to the next one.
        if i + 1 < ports.len() && !port_is_free(port) {
            continue;
        }
        match Session::new_with_opts(dir.to_path_buf(), opts(port)).await {
            Ok(session) => return Ok(session),
            Err(e) => last_error = Some(e),
        }
    }
    Err(match last_error {
        Some(e) => format!("Failed to create torrent session: {e:#}").into(),
        None => "Failed to create torrent session: no port to listen on".into(),
    })
}

/// Download progress statistics
struct DownloadStats {
    downloaded: u64,
    total: u64,
    speed: f64,
    eta: String,
    progress_pct: f32,
}

impl DownloadStats {
    fn format_sizes(&self) -> (String, String) {
        (
            humansize::format_size(self.downloaded, humansize::BINARY),
            humansize::format_size(self.total, humansize::BINARY),
        )
    }

    fn format_speed(&self) -> String {
        humansize::format_size(self.speed as u64, humansize::BINARY)
    }
}

// ============================================================================
// Helper Functions
// ============================================================================

fn format_eta(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3600, (s % 3600) / 60),
    }
}

/// Have the chosen files (every file when `selected` is `None`) been
/// downloaded?
///
/// Only once the torrent is past `Initializing` (KGE-119). While librqbit
/// checks what is already on disk, `file_progress` is empty,
/// `progress_bytes` is the bytes checked so far and `total_bytes` is every
/// file: when the check ends the two are equal although nothing was
/// downloaded, and an earlier version stopped there with the chosen files
/// still empty.
fn download_finished(
    stats: &librqbit::TorrentStats,
    file_infos: &FileInfoList,
    selected: Option<&BTreeSet<usize>>,
) -> bool {
    use librqbit::TorrentStatsState as State;
    if !matches!(stats.state, State::Live | State::Paused) {
        return false;
    }
    if file_infos.is_empty() || stats.file_progress.is_empty() {
        // No per-file progress: trust only librqbit's own verdict.
        return stats.finished;
    }
    let (downloaded, total) =
        calculate_progress(file_infos, &stats.file_progress, selected, (0, 0));
    (total > 0 && downloaded >= total) || (stats.finished && selected.is_some())
}

/// Is librqbit still checking what is already on disk?
fn is_checking(stats: &librqbit::TorrentStats) -> bool {
    matches!(
        stats.state,
        librqbit::TorrentStatsState::Initializing { .. }
    )
}

/// Bytes downloaded and total size of the selected files (every file when
/// `selected` is `None`).
fn calculate_progress(
    file_infos: &FileInfoList,
    file_progress: &[u64],
    selected: Option<&BTreeSet<usize>>,
    fallback: (u64, u64),
) -> (u64, u64) {
    if file_infos.is_empty() || file_progress.is_empty() {
        return fallback;
    }
    let wanted = |i: &usize| selected.is_none_or(|s| s.contains(i));
    let downloaded: u64 = file_progress
        .iter()
        .enumerate()
        .filter(|(i, _)| wanted(i))
        .map(|(_, b)| *b)
        .sum();
    let total: u64 = file_infos
        .iter()
        .enumerate()
        .filter(|(i, _)| wanted(i))
        .map(|(_, (_, size))| *size)
        .sum();
    (downloaded, total)
}

/// MiB/s (librqbit's speed unit) to bytes per second.
fn mibps_to_bps(mbps: f64) -> u64 {
    (mbps.max(0.0) * 1024.0 * 1024.0) as u64
}

/// `torrent_stats` payload from librqbit's statistics. librqbit 8 does not
/// tell seeders from leechers nor expose tracker states, so those stay empty.
fn swarm_stats(
    stats: &librqbit::TorrentStats,
    downloaded: u64,
    size: u64,
    files: (Option<usize>, usize),
) -> TorrentStats {
    let (peers, connecting, known, down, up) = match &stats.live {
        Some(live) => {
            let p = &live.snapshot.peer_stats;
            (
                p.live as u64,
                Some(p.connecting as u64),
                Some(p.seen as u64),
                mibps_to_bps(live.download_speed.mbps),
                mibps_to_bps(live.upload_speed.mbps),
            )
        }
        None => (0, None, None, 0, 0),
    };
    TorrentStats {
        peers,
        peers_connecting: connecting,
        peers_known: known,
        download_bps: down,
        upload_bps: up,
        downloaded,
        uploaded: stats.uploaded_bytes,
        size,
        ratio: selection::ratio(stats.uploaded_bytes, size),
        files_selected: Some(files.0.unwrap_or(files.1)),
        files_total: Some(files.1),
        ..Default::default()
    }
}

/// Run `fut`, giving up with [`crate::KgetError::Cancelled`] as soon as
/// `cancel` is set (checked every 200 ms).
async fn cancellable<T>(
    cancel: &AtomicBool,
    fut: impl Future<Output = Result<T, BoxError>>,
) -> Result<T, BoxError> {
    tokio::pin!(fut);
    loop {
        tokio::select! {
            r = &mut fut => return r,
            _ = tokio::time::sleep(Duration::from_millis(200)) => {
                if cancel.load(Ordering::Relaxed) {
                    return Err(Box::new(crate::KgetError::Cancelled));
                }
            }
        }
    }
}

fn is_magnet(source: &str) -> bool {
    source.to_ascii_lowercase().starts_with("magnet:")
}

/// The torrent behind `source`, without downloading its files. A magnet link
/// asks the peers once in each of `rounds`; a `.torrent` has all that time for
/// its only try.
async fn fetch_torrent(
    session: &Arc<Session>,
    source: &str,
    rounds: &[Duration],
    cancel: &AtomicBool,
) -> Result<ListOnlyResponse, BoxError> {
    let total: Duration = rounds.iter().sum();
    let magnet = is_magnet(source);
    let whole = [total];
    for round in if magnet { rounds } else { &whole } {
        let add = add_source(source)?;
        let listed = cancellable(cancel, async {
            session
                .add_torrent(
                    add,
                    Some(AddTorrentOptions {
                        list_only: true,
                        ..Default::default()
                    }),
                )
                .await
                .map_err(|e| BoxError::from(format!("Failed to read torrent: {e}")))
        });
        match tokio::time::timeout(*round, listed).await {
            Ok(Ok(AddTorrentResponse::ListOnly(resp))) => return Ok(resp),
            Ok(Ok(_)) => return Err("Torrent metadata was not returned".into()),
            Ok(Err(e)) => return Err(e),
            Err(_) => {}
        }
    }
    let secs = total.as_secs();
    Err(if magnet {
        format!(
            "No peer sent the file list of this magnet link in {secs} seconds. \
             Try again later or use another link."
        )
    } else {
        format!("The torrent file was not received in {secs} seconds.")
    }
    .into())
}

/// Whether the DHT names a peer of this torrent other than this very session,
/// which announces itself there.
async fn dht_names_peers(session: Arc<Session>, info_hash: librqbit::dht::Id20) -> bool {
    use futures_util::StreamExt;
    let Some(dht) = session.get_dht() else {
        return false;
    };
    let own_port = session.announce_port();
    let others = dht
        .get_peers(info_hash, None)
        .filter(|peer| std::future::ready(Some(peer.port()) != own_port));
    let mut others = std::pin::pin!(others);
    let first = tokio::time::timeout(Duration::from_secs(10), others.next()).await;
    matches!(first, Ok(Some(_)))
}

/// `AddTorrent` for a magnet link, `http(s)://…/.torrent` URL or local file.
fn add_source(source: &str) -> Result<AddTorrent<'static>, BoxError> {
    let lower = source.to_ascii_lowercase();
    if is_magnet(source) || lower.starts_with("http://") || lower.starts_with("https://") {
        Ok(AddTorrent::from_url(source.to_string()))
    } else {
        let bytes = std::fs::read(source)
            .map_err(|e| format!("Cannot read torrent file '{}': {}", source, e))?;
        Ok(AddTorrent::from_bytes(bytes))
    }
}

/// File names and sizes of a `list_only` response, in torrent order.
fn listed_files(resp: &ListOnlyResponse) -> Result<FileInfoList, BoxError> {
    let files = resp
        .info
        .iter_file_details()
        .map(|fd| (fd.filename.to_string(), fd.len))
        .collect();
    Ok(files)
}

fn emit_files_json(file_infos: &FileInfoList) {
    if file_infos.is_empty() {
        return;
    }
    let v: Vec<_> = file_infos
        .iter()
        .map(|(name, size)| serde_json::json!({ "name": name, "size": size }))
        .collect();
    println!("FILES: {}", serde_json::Value::Array(v));
}

fn emit_file_progress_json(file_infos: &FileInfoList, file_progress: &[u64]) {
    if file_infos.is_empty() || file_progress.is_empty() {
        return;
    }
    let v: Vec<_> = file_infos
        .iter()
        .enumerate()
        .map(|(i, (name, size))| {
            let downloaded = file_progress.get(i).copied().unwrap_or(0);
            let pct = if *size > 0 {
                (downloaded as f64 / *size as f64) * 100.0
            } else {
                100.0
            };
            serde_json::json!({
                "idx": i,
                "name": name,
                "downloaded": downloaded,
                "size": size,
                "pct": (pct * 10.0).round() / 10.0,
            })
        })
        .collect();
    println!("FILE_PROGRESS: {}", serde_json::Value::Array(v));
}

// ============================================================================
// NativeTorrentDownloader
// ============================================================================

/// Native torrent downloader using librqbit
pub struct NativeTorrentDownloader {
    magnet: String,
    output_dir: String,
    quiet: bool,
    proxy: ProxyConfig,
    _optimizer: Optimizer,
    config: TorrentConfig,
    cancel: Arc<AtomicBool>,
    files_cb: Option<FilesCb>,
    file_progress_cb: Option<FileProgressCb>,
    stats_cb: Option<StatsCb>,
    status_cb: Option<Arc<dyn Fn(String) + Send + Sync>>,
    progress_cb: Option<Arc<dyn Fn(f32) + Send + Sync>>,
    selection: FileSelection,
    seed: SeedLimits,
    stall_limits: Limits,
}

/// What the progress and seeding loops need to know about the torrent.
#[derive(Clone, Copy)]
struct LoopCtx<'a> {
    name: &'a str,
    file_infos: &'a FileInfoList,
    /// Indices being downloaded (`None` = every file)
    selected: Option<&'a BTreeSet<usize>>,
    progress_bar: &'a indicatif::ProgressBar,
    /// librqbit has a list of peers that it goes back to after a pause
    keeps_peers: bool,
}

/// What the download loop has reported so far.
#[derive(Default)]
struct Reported {
    /// Bytes downloaded at the previous reading, and when it was taken.
    /// `None` until librqbit has checked the files: what was already on disk
    /// is not download speed.
    last: Option<(u64, Instant)>,
    /// Percentage of the last status message
    status_pct: f32,
    /// [`CHECKING_STATUS`] is the current status
    checking: bool,
    /// Why nothing comes, and for how many seconds
    stall: Option<(TorrentStall, u64)>,
}

impl NativeTorrentDownloader {
    pub fn new(
        magnet: String,
        output_dir: String,
        quiet: bool,
        proxy: ProxyConfig,
        optimizer: Optimizer,
    ) -> Self {
        Self {
            magnet,
            output_dir,
            quiet,
            proxy,
            _optimizer: optimizer,
            config: TorrentConfig::default(),
            cancel: Arc::new(AtomicBool::new(false)),
            files_cb: None,
            file_progress_cb: None,
            stats_cb: None,
            status_cb: None,
            progress_cb: None,
            selection: FileSelection::default(),
            seed: SeedLimits::default(),
            stall_limits: Limits::default(),
        }
    }

    /// Download only these files (`--select`, `--select-glob`).
    pub fn set_selection(&mut self, selection: FileSelection) {
        self.selection = selection;
    }

    /// Keep seeding after the download until one of these limits is reached.
    pub fn set_seed_limits(&mut self, seed: SeedLimits) {
        self.seed = seed;
    }

    /// Apply port / DHT settings from the torrent configuration.
    pub fn set_config(&mut self, config: TorrentConfig) {
        self.config = config;
    }

    /// Token that stops the download when set to `true`.
    pub fn set_cancel_token(&mut self, cancel: Arc<AtomicBool>) {
        self.cancel = cancel;
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn set_status_callback<F>(&mut self, cb: F)
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        self.status_cb = Some(Arc::new(cb));
    }

    pub fn set_progress_callback<F>(&mut self, cb: F)
    where
        F: Fn(f32) + Send + Sync + 'static,
    {
        self.progress_cb = Some(Arc::new(cb));
    }

    fn emit_status(&self, msg: impl Into<String>) {
        let msg = msg.into();
        if let Some(cb) = &self.status_cb {
            cb(msg.clone());
        }
        if !self.quiet {
            print(&msg, self.quiet);
        }
    }

    fn emit_progress(&self, p: f32) {
        if let Some(cb) = &self.progress_cb {
            cb(p.clamp(0.0, 1.0));
        }
    }

    pub async fn download(&self) -> Result<(), BoxError> {
        self.emit_status(format!("Starting native torrent download: {}", self.magnet));
        self.emit_progress(0.0);

        if self.proxy.enabled {
            self.emit_status(
                "Warning: the native torrent client does not use the configured proxy",
            );
        }

        let output_path = self.ensure_output_dir()?;
        let session = self.create_session(&output_path).await?;
        let (handle, keeps_peers) = match self.add_torrent(&session).await {
            Ok(added) => added,
            Err(e) => {
                session.stop().await;
                return Err(e);
            }
        };

        if let Err(e) = self.wait_for_metadata(&handle).await {
            session.stop().await;
            return Err(e);
        }

        let name = handle.name().unwrap_or_else(|| "Torrent".to_string());
        let file_infos = self.extract_file_infos(&handle);
        let selected: Option<BTreeSet<usize>> =
            handle.only_files().map(|v| v.into_iter().collect());

        if let Some(cb) = &self.files_cb {
            cb(file_infos.clone());
        }
        if !self.quiet {
            emit_files_json(&file_infos);
        }

        let (_, size) = calculate_progress(
            &file_infos,
            &vec![0; file_infos.len()],
            selected.as_ref(),
            (0, handle.stats().total_bytes),
        );
        match &selected {
            Some(sel) => self.emit_status(format!(
                "Downloading: {} ({} of {} files, {} bytes)",
                name,
                sel.len(),
                file_infos.len(),
                size
            )),
            None => self.emit_status(format!("Downloading: {} ({} bytes)", name, size)),
        }

        let progress_bar = create_progress_bar(
            self.quiet,
            format!("Downloading {}", name),
            Some(size),
            false,
        );

        let ctx = LoopCtx {
            name: &name,
            file_infos: &file_infos,
            selected: selected.as_ref(),
            progress_bar: &progress_bar,
            keeps_peers,
        };
        if let Err(e) = self.run_download_loop(&session, &handle, &ctx).await {
            drop(handle);
            session.stop().await;
            return Err(e);
        }

        self.emit_progress(1.0);
        progress_bar.finish_with_message(format!("✓ {} downloaded successfully!", name));
        self.emit_status(format!("Download complete: {}", name));

        if self.seed.seeds() {
            self.seed_until_limit(&handle, &ctx, size).await;
        }

        drop(handle);
        session.stop().await;

        Ok(())
    }

    fn ensure_output_dir(&self) -> Result<PathBuf, BoxError> {
        let path = PathBuf::from(&self.output_dir);
        if !path.exists() {
            std::fs::create_dir_all(&path)?;
        }
        Ok(path)
    }

    async fn create_session(
        &self,
        output_path: &std::path::Path,
    ) -> Result<Arc<Session>, BoxError> {
        self.emit_status("Initializing BitTorrent session...");

        session_on_free_port(output_path, &candidate_ports(self.config.port), |port| {
            SessionOptions {
                dht: dht_options(self.config.dht_enabled, Some(port)),
                persistence: None,
                // Only map ports automatically when the user did not pick one.
                listen: Some(listener(port, self.config.port.is_none())),
                ..Default::default()
            }
        })
        .await
    }

    fn torrent_options(&self) -> AddTorrentOptions {
        AddTorrentOptions {
            overwrite: true,
            peer_limit: self.config.peer_limit(),
            peer_opts: Some(PeerConnectionOptions {
                read_write_timeout: Some(self.stall_limits.peer),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    /// Start the torrent. Also tells whether librqbit has a list of its peers.
    async fn add_torrent(
        &self,
        session: &Arc<Session>,
    ) -> Result<(Arc<librqbit::ManagedTorrent>, bool), BoxError> {
        self.emit_status("Adding torrent...");

        let mut opts = self.torrent_options();
        let mut add = add_source(&self.magnet)?;

        if is_magnet(&self.magnet) || !self.selection.is_empty() {
            // Fetch the file list first (the peers seen while resolving a
            // magnet are reused), then add the torrent with only the chosen
            // files, so only they are downloaded. librqbit (9.0.1 and 9.1.0
            // alike) still creates the other files: a piece that crosses into
            // one of them is written there, so it can reach its full length.
            // It is sparse where the file system allows it (KGE-111; see the
            // README and docs/DESKTOP.md).
            self.emit_status("Fetching torrent metadata from peers...");
            let fetch = fetch_torrent(session, &self.magnet, &METADATA_ROUNDS, &self.cancel);
            let resp = tokio::select! {
                resp = fetch => resp?,
                never = self.tell_search() => match never {},
            };
            if self.selection.is_empty() {
                // A magnet may name its files (`so=`, BEP 53); that is not in
                // the torrent's bytes.
                opts.only_files = resp.only_files.clone();
            } else {
                let names: Vec<String> = listed_files(&resp)?.into_iter().map(|f| f.0).collect();
                let only = self.selection.resolve(&names)?;
                if let Some(only) = &only {
                    self.emit_status(format!("Selected {} of {} files", only.len(), names.len()));
                }
                opts.only_files = only;
            }
            opts.initial_peers = Some(resp.seen_peers);
            add = AddTorrent::from_bytes(resp.torrent_bytes);
        }

        let keeps_peers = opts.initial_peers.as_ref().is_some_and(|p| !p.is_empty());
        let added = cancellable(&self.cancel, async {
            session
                .add_torrent(add, Some(opts))
                .await
                .map_err(|e| BoxError::from(format!("Failed to add torrent: {e}")))
        })
        .await;
        match added {
            Ok(AddTorrentResponse::Added(_, handle)) => Ok((handle, keeps_peers)),
            Ok(AddTorrentResponse::AlreadyManaged(_, handle)) => {
                self.emit_status("Torrent already exists, resuming...");
                Ok((handle, false))
            }
            Ok(AddTorrentResponse::ListOnly(_)) => {
                Err("Torrent was added in list-only mode".into())
            }
            Err(e) => Err(e),
        }
    }

    /// Say once per second that the file list is still missing. librqbit does
    /// not tell how many peers it asks.
    async fn tell_search(&self) -> std::convert::Infallible {
        let start = Instant::now();
        loop {
            if let Some(cb) = &self.stats_cb {
                cb(self.with_limits(TorrentStats {
                    stall: Some(TorrentStall::Metadata),
                    stalled_secs: Some(start.elapsed().as_secs()),
                    ..Default::default()
                }));
            }
            tokio::time::sleep(Duration::from_millis(PROGRESS_UPDATE_INTERVAL_MS)).await;
        }
    }

    async fn wait_for_metadata(
        &self,
        handle: &Arc<librqbit::ManagedTorrent>,
    ) -> Result<(), BoxError> {
        self.emit_status("Fetching torrent metadata from peers...");

        let timeout = Duration::from_secs(METADATA_TIMEOUT_SECS);
        let start = Instant::now();

        loop {
            if start.elapsed() > timeout {
                return Err("Timeout waiting for torrent metadata. No peers found.".into());
            }
            if self.is_cancelled() {
                return Err(Box::new(crate::KgetError::Cancelled));
            }

            let stats = handle.stats();

            if let Some(error) = &stats.error {
                return Err(format!("Torrent error: {}", error).into());
            }

            if stats.total_bytes > 0 {
                return Ok(());
            }

            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    fn extract_file_infos(&self, handle: &Arc<librqbit::ManagedTorrent>) -> FileInfoList {
        handle
            .with_metadata(|meta| {
                meta.file_infos
                    .iter()
                    .map(|f| (f.relative_filename.to_string_lossy().to_string(), f.len))
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn run_download_loop(
        &self,
        session: &Arc<Session>,
        handle: &Arc<librqbit::ManagedTorrent>,
        ctx: &LoopCtx<'_>,
    ) -> Result<(), BoxError> {
        let mut reported = Reported::default();
        let trackers = !handle.shared().trackers.is_empty();
        let mut watch = Watch::new(self.stall_limits, trackers, Instant::now());
        // The tracker of a private torrent is the only source of its peers,
        // and may ban who announces too often.
        let private = handle
            .with_metadata(|m| m.info.info().private)
            .unwrap_or(true);
        let may_restart = !private && (ctx.keeps_peers || session.get_dht().is_some());
        let mut dht_answer: Option<tokio::task::JoinHandle<bool>> = None;

        loop {
            if self.is_cancelled() {
                ctx.progress_bar.abandon_with_message("Cancelled");
                return Err(Box::new(crate::KgetError::Cancelled));
            }
            let stats = handle.stats();
            let finished = download_finished(&stats, ctx.file_infos, ctx.selected);
            let mut connect_again = false;
            if is_checking(&stats) {
                watch.checking(Instant::now());
            } else if let Some(live) = &stats.live {
                let peers = &live.snapshot.peer_stats;
                let reading = Reading {
                    fetched: live.snapshot.fetched_bytes,
                    live: peers.live.into(),
                    known: peers.seen.into(),
                };
                connect_again = watch.read(reading, Instant::now()) && !finished && may_restart;
            }
            reported.stall = watch.stall(Instant::now()).filter(|_| !finished);
            self.report(&stats, ctx, &mut reported);
            let has_data = stats.progress_bytes > 0;
            if !finished
                && !is_checking(&stats)
                && let Some(secs) = watch.overdue(has_data, Instant::now())
            {
                let stalled = crate::torrent::Stalled { secs, has_data };
                ctx.progress_bar.abandon_with_message(stalled.to_string());
                return Err(Box::new(stalled));
            }

            if finished {
                break;
            }

            if let Some(error) = &stats.error {
                ctx.progress_bar
                    .abandon_with_message(format!("Error: {}", error));
                return Err(format!("Download failed: {}", error).into());
            }

            if !connect_again {
                // Data came meanwhile: an old answer is worth nothing later.
                if let Some(asked) = dht_answer.take() {
                    asked.abort();
                }
            } else if !ctx.keeps_peers {
                // Everything goes on while the DHT is asked.
                let asked = dht_answer.get_or_insert_with(|| {
                    tokio::spawn(dht_names_peers(session.clone(), handle.info_hash()))
                });
                connect_again = false;
                if asked.is_finished() {
                    connect_again = asked.await.unwrap_or(false);
                    dht_answer = None;
                    if !connect_again {
                        watch.postpone(Instant::now());
                    }
                }
            }

            // The pause fails if the torrent stopped by itself meanwhile: the
            // next reading tells why.
            if connect_again && session.pause(handle).await.is_ok() {
                session
                    .unpause(handle)
                    .await
                    .map_err(|e| format!("Failed to resume the torrent: {e:#}"))?;
                watch.restarted(Instant::now());
            }

            tokio::time::sleep(Duration::from_millis(PROGRESS_UPDATE_INTERVAL_MS)).await;
        }

        Ok(())
    }

    /// Report one reading of librqbit's statistics: callbacks, progress bar
    /// and `PROGRESS:` line.
    fn report(&self, stats: &librqbit::TorrentStats, ctx: &LoopCtx<'_>, reported: &mut Reported) {
        let LoopCtx {
            name,
            file_infos,
            selected,
            progress_bar,
            ..
        } = *ctx;
        let checking = is_checking(stats);
        let download_stats = self.compute_stats(stats, file_infos, selected, reported.last);
        reported.last = (!checking).then(|| (download_stats.downloaded, Instant::now()));

        let (downloaded_str, total_str) = download_stats.format_sizes();
        let msg = format!(
            "{} - {:.1}% ({}/{})",
            name, download_stats.progress_pct, downloaded_str, total_str
        );
        progress_bar.set_position(download_stats.downloaded);
        progress_bar.set_message(if checking {
            format!("{name} - {CHECKING_STATUS}")
        } else if let Some((stall, secs)) = reported.stall {
            format!("{msg} - {} ({})", stall.text(), format_eta(secs as f64))
        } else {
            msg.clone()
        });

        // Nothing changes during the check, and frontends replace the status
        // text on every progress update: report the 0% once, before the status.
        if !(checking && reported.checking) {
            self.emit_progress(download_stats.progress_pct / 100.0);
            if let Some(cb) = &self.stats_cb {
                let mut s = self.with_limits(swarm_stats(
                    stats,
                    download_stats.downloaded,
                    download_stats.total,
                    (selected.map(|s| s.len()), file_infos.len()),
                ));
                (s.stall, s.stalled_secs) = reported.stall.unzip();
                cb(s);
            }
        }
        if let Some(cb) = &self.file_progress_cb
            && !stats.file_progress.is_empty()
        {
            cb(stats.file_progress.clone());
        }

        // Line-oriented output for external parsers (never in quiet/JSONL mode)
        if !self.quiet {
            progress_bar.suspend(|| {
                println!(
                    "PROGRESS: {:.1}% ({}/{}) SPEED: {}/s ETA: {}",
                    download_stats.progress_pct,
                    downloaded_str,
                    total_str,
                    download_stats.format_speed(),
                    download_stats.eta
                );
                emit_file_progress_json(file_infos, &stats.file_progress);
            });
        }

        if checking {
            if !reported.checking {
                self.emit_status(CHECKING_STATUS);
            }
        } else if reported.checking
            || (download_stats.progress_pct - reported.status_pct).abs() >= PROGRESS_EMIT_THRESHOLD
        {
            self.emit_status(msg);
            reported.status_pct = download_stats.progress_pct;
        }
        reported.checking = checking;
    }

    /// Add the configured seeding limits to a stats payload.
    fn with_limits(&self, mut s: TorrentStats) -> TorrentStats {
        s.seed_ratio_limit = self.seed.ratio;
        s.seed_time_limit_secs = self.seed.time.map(|t| t.as_secs());
        s
    }

    /// Keep the torrent running after the download until a seeding limit is
    /// reached or the job is cancelled (either way the download succeeded).
    async fn seed_until_limit(
        &self,
        handle: &Arc<librqbit::ManagedTorrent>,
        ctx: &LoopCtx<'_>,
        size: u64,
    ) {
        let mut limits = Vec::new();
        if let Some(r) = self.seed.ratio {
            limits.push(format!("ratio {r}"));
        }
        if let Some(t) = self.seed.time {
            limits.push(format_eta(t.as_secs_f64()));
        }
        self.emit_status(format!("Seeding until {}", limits.join(" or ")));
        let start = Instant::now();
        loop {
            if self.is_cancelled() {
                self.emit_status("Seeding stopped");
                return;
            }
            let stats = handle.stats();
            if let Some(error) = &stats.error {
                self.emit_status(format!("Seeding stopped: {error}"));
                return;
            }
            let mut s = self.with_limits(swarm_stats(
                &stats,
                size,
                size,
                (ctx.selected.map(|s| s.len()), ctx.file_infos.len()),
            ));
            s.seeding = true;
            s.seeding_secs = Some(start.elapsed().as_secs());
            let up = humansize::format_size(s.upload_bps, humansize::BINARY);
            ctx.progress_bar.set_message(format!(
                "{} - seeding, ratio {:.2}, {} peers, up {}/s",
                ctx.name, s.ratio, s.peers, up
            ));
            if !self.quiet {
                ctx.progress_bar.suspend(|| {
                    println!(
                        "SEEDING: ratio {:.2} UP: {}/s PEERS: {}",
                        s.ratio, up, s.peers
                    )
                });
            }
            if let Some(cb) = &self.stats_cb {
                cb(s);
            }
            match self
                .seed
                .should_stop(stats.uploaded_bytes, size, start.elapsed())
            {
                Some(SeedStop::Ratio) => {
                    self.emit_status("Seed ratio reached");
                    return;
                }
                Some(SeedStop::Time) => {
                    self.emit_status("Seeding time limit reached");
                    return;
                }
                None => {}
            }
            tokio::time::sleep(Duration::from_millis(PROGRESS_UPDATE_INTERVAL_MS)).await;
        }
    }

    /// While librqbit checks the files, `progress_bytes` counts the bytes
    /// checked, not downloaded, so nothing counts as downloaded (KGE-120).
    /// 100% means every chosen byte is there, never a rounded 99.99%.
    fn compute_stats(
        &self,
        stats: &librqbit::TorrentStats,
        file_infos: &FileInfoList,
        selected: Option<&BTreeSet<usize>>,
        last: Option<(u64, Instant)>,
    ) -> DownloadStats {
        let (downloaded, total) = if is_checking(stats) {
            let none = vec![0; file_infos.len()];
            calculate_progress(file_infos, &none, selected, (0, stats.total_bytes))
        } else {
            calculate_progress(
                file_infos,
                &stats.file_progress,
                selected,
                (stats.progress_bytes, stats.total_bytes),
            )
        };

        let progress_pct = if total == 0 {
            0.0
        } else if downloaded >= total {
            100.0
        } else {
            ((downloaded as f64 / total as f64 * 100.0) as f32).min(99.9)
        };

        let speed = match last {
            Some((bytes, at)) if at.elapsed() > Duration::ZERO => {
                downloaded.saturating_sub(bytes) as f64 / at.elapsed().as_secs_f64()
            }
            _ => 0.0,
        };

        let eta = if speed > 0.0 && total > downloaded {
            format_eta((total - downloaded) as f64 / speed)
        } else {
            "--".to_string()
        };

        DownloadStats {
            downloaded,
            total,
            speed,
            eta,
            progress_pct,
        }
    }
}

// ============================================================================
// Public API
// ============================================================================

/// Download a magnet link or `.torrent` using the native torrent client
pub fn download_magnet_native(
    magnet: &str,
    output_dir: &str,
    quiet: bool,
    proxy: ProxyConfig,
    optimizer: Optimizer,
    callbacks: TorrentCallbacks,
    opts: TorrentOptions,
) -> Result<(), BoxError> {
    let mut downloader = NativeTorrentDownloader::new(
        magnet.to_string(),
        output_dir.to_string(),
        quiet,
        proxy,
        optimizer,
    );
    let patience = crate::torrent::stall_timeout(&opts.config);
    downloader.set_config(opts.config);
    if let Some(cancel) = opts.cancel {
        downloader.set_cancel_token(cancel);
    }
    downloader.files_cb = opts.on_files;
    downloader.file_progress_cb = opts.on_file_progress;
    downloader.stats_cb = opts.on_stats;
    downloader.set_selection(opts.selection);
    downloader.set_seed_limits(opts.seed);
    if let Some(secs) = patience {
        downloader.stall_limits.give_up_after(secs);
    }

    if let Some(status) = callbacks.status {
        downloader.set_status_callback(move |s| status(s));
    }

    if let Some(progress) = callbacks.progress {
        downloader.set_progress_callback(move |p| progress(p));
    }

    tokio::runtime::Runtime::new()?.block_on(downloader.download())
}

/// Fetch the metadata of a magnet link or `.torrent` and return its files
/// `(path, size)` in torrent order, without downloading anything.
pub fn list_files_native(
    source: &str,
    config: &TorrentConfig,
    cancel: Option<Arc<AtomicBool>>,
) -> Result<Vec<(String, u64)>, BoxError> {
    let cancel = cancel.unwrap_or_default();
    tokio::runtime::Runtime::new()?.block_on(async {
        let opts = SessionOptions {
            dht: dht_options(config.dht_enabled, config.port),
            persistence: None,
            ..Default::default()
        };
        let session = Session::new_with_opts(std::env::temp_dir(), opts)
            .await
            .map_err(|e| format!("Failed to create torrent session: {}", e))?;
        let listed = fetch_torrent(&session, source, &METADATA_ROUNDS, &cancel).await;
        session.stop().await;
        listed_files(&listed?)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use librqbit::TorrentStatsState as State;

    fn stats(state: State, file_progress: Vec<u64>, finished: bool) -> librqbit::TorrentStats {
        librqbit::TorrentStats {
            state,
            file_progress,
            error: None,
            progress_bytes: 0,
            uploaded_bytes: 0,
            total_bytes: 0,
            finished,
            live: None,
        }
    }

    #[test]
    fn a_configured_port_is_the_only_one_tried() {
        assert_eq!(candidate_ports(Some(51413)), [51413]);
        assert_eq!(candidate_ports(Some(0)), [0]);
    }

    #[test]
    fn default_ports_end_with_one_chosen_by_the_system() {
        let ports = candidate_ports(None);
        assert_eq!(ports.first(), Some(&6881));
        assert_eq!(ports.get(8), Some(&6889));
        assert_eq!(ports.last(), Some(&0));
    }

    #[test]
    fn a_port_in_use_is_not_free() {
        let any = (std::net::Ipv4Addr::UNSPECIFIED, 0);
        let tcp = std::net::TcpListener::bind(any).unwrap();
        assert!(!port_is_free(tcp.local_addr().unwrap().port()));
        let udp = std::net::UdpSocket::bind(any).unwrap();
        assert!(!port_is_free(udp.local_addr().unwrap().port()));
    }

    #[test]
    fn only_a_chosen_number_of_peers_is_a_limit() {
        let limit = |config: &str| {
            let mut dl = NativeTorrentDownloader::new(
                "magnet:?".into(),
                ".".into(),
                true,
                ProxyConfig::default(),
                Optimizer::default(),
            );
            dl.set_config(serde_json::from_str(config).unwrap());
            dl.torrent_options().peer_limit
        };
        // The 50 that KGet 1.9 saved for everyone is not a choice.
        let old = serde_json::to_string(&TorrentConfig::default()).unwrap();
        assert!(old.contains(r#""max_peers":50"#), "{old}");
        assert_eq!(limit(&old), None);
        // Written by hand.
        assert_eq!(limit(&old.replace(":50", ":80")), Some(80));
        // `--max-peers`, also with the same number.
        for (chosen, expected) in [(50, 50), (7, 7), (0, 1)] {
            let mut config = TorrentConfig::default();
            config.set_peer_limit(chosen);
            let saved = serde_json::to_string(&config).unwrap();
            assert_eq!(limit(&saved), Some(expected));
        }
    }

    #[tokio::test]
    async fn peers_can_connect_over_ipv4_and_ipv6() {
        let dir = tempfile::tempdir().unwrap();
        let session = session_on_free_port(dir.path(), &[0], |port| SessionOptions {
            listen: Some(listener(port, false)),
            ..local_options(port)
        })
        .await
        .unwrap();
        let port = port_of(&session);
        let connect = |ip: IpAddr| std::net::TcpStream::connect((ip, port)).is_ok();
        assert!(connect(Ipv4Addr::LOCALHOST.into()));
        // Some CI machines and containers have no IPv6.
        if std::net::TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_ok() {
            assert!(connect(Ipv6Addr::LOCALHOST.into()));
        }
        assert!(!port_is_free(port));
        session.stop().await;
    }

    /// Only this machine: no DHT, no UPnP, no local discovery.
    fn local_options(port: u16) -> SessionOptions {
        SessionOptions {
            dht: None,
            persistence: None,
            disable_local_service_discovery: true,
            listen: Some(ListenerOptions {
                listen_addr: ([127, 0, 0, 1], port).into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    async fn local_session(dir: &std::path::Path) -> Arc<Session> {
        session_on_free_port(dir, &[0], local_options)
            .await
            .unwrap()
    }

    fn port_of(session: &Session) -> u16 {
        session.listen_addr().unwrap().port()
    }

    /// Two torrents at once: the second must start while the first one holds
    /// its port, also when the port was taken after the check.
    #[tokio::test]
    async fn a_second_session_takes_the_next_port() {
        let dir = tempfile::tempdir().unwrap();
        let first = local_session(dir.path()).await;
        let taken = port_of(&first);
        let second = session_on_free_port(dir.path(), &[taken, 0], local_options)
            .await
            .unwrap();
        assert_ne!(port_of(&second), taken);
        // The port the user picked is not replaced by another.
        let error = session_on_free_port(dir.path(), &[taken], local_options)
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("torrent session"), "{error}");
        first.stop().await;
        second.stop().await;
    }

    /// A tracker that names one peer on this machine, `answers` times.
    async fn tracker(port: u16, answers: u64) -> wiremock::MockServer {
        let mut body = b"d8:intervali1800e5:peers6:".to_vec();
        body.extend([127, 0, 0, 1]);
        body.extend(port.to_be_bytes());
        body.push(b'e');
        let server = wiremock::MockServer::start().await;
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_bytes(body))
            .up_to_n_times(answers)
            .mount(&server)
            .await;
        let refusal = b"d14:failure reason22:announce too frequentlye";
        wiremock::Mock::given(wiremock::matchers::any())
            .respond_with(wiremock::ResponseTemplate::new(200).set_body_bytes(refusal))
            .mount(&server)
            .await;
        server
    }

    /// A `.torrent` without trackers.
    struct TestTorrent {
        hash: String,
        bytes: Vec<u8>,
    }

    /// A session that seeds two files, and their torrent.
    async fn seeder(dir: &std::path::Path, private: bool) -> (Arc<Session>, TestTorrent) {
        let files = dir.join("free");
        std::fs::create_dir(&files).unwrap();
        std::fs::write(files.join("a.bin"), vec![7u8; 100_000]).unwrap();
        std::fs::write(files.join("b.bin"), vec![8u8; 50_000]).unwrap();
        let torrent = librqbit::create_torrent(
            &files,
            Default::default(),
            &librqbit::spawn_utils::BlockingSpawner::new(1),
        )
        .await
        .unwrap();
        let mut bytes = torrent.as_bytes().unwrap().to_vec();
        if private {
            // The last key of the last dictionary (`info`).
            assert!(bytes.ends_with(b"ee"));
            bytes.splice(bytes.len() - 2..bytes.len() - 2, *b"7:privatei1e");
        }
        let session = local_session(dir).await;
        let opts = AddTorrentOptions {
            overwrite: true,
            output_folder: Some(files.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let handle = session
            .add_torrent(AddTorrent::from_bytes(bytes.clone()), Some(opts))
            .await
            .unwrap()
            .into_handle()
            .unwrap();
        handle.wait_until_completed().await.unwrap();
        let hash = handle.info_hash().as_string();
        (session, TestTorrent { hash, bytes })
    }

    /// The files a magnet names (`so=`) are the only ones downloaded, and
    /// `--select` has the last word.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_magnet_keeps_its_own_choice_of_files() {
        let shared = tempfile::tempdir().unwrap();
        let (seeder, TestTorrent { hash, .. }) = seeder(shared.path(), false).await;
        let tracker = tracker(port_of(&seeder), u64::MAX).await;
        let link = format!("magnet:?xt=urn:btih:{hash}&tr={}/announce", tracker.uri());
        let first_file = FileSelection {
            indices: vec![0],
            ..Default::default()
        };
        for (magnet, select, expected) in [
            (
                format!("{link}&so=1"),
                FileSelection::default(),
                Some(vec![1]),
            ),
            (format!("{link}&so=1"), first_file, Some(vec![0])),
            (link.clone(), FileSelection::default(), None),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let session = local_session(dir.path()).await;
            let mut downloader = NativeTorrentDownloader::new(
                magnet.clone(),
                dir.path().to_string_lossy().into_owned(),
                true,
                ProxyConfig::default(),
                Optimizer::new(),
            );
            downloader.set_selection(select);
            let (handle, _) = downloader.add_torrent(&session).await.unwrap();
            assert_eq!(handle.only_files(), expected, "{magnet}");
            session.stop().await;
        }
        seeder.stop().await;
    }

    /// The only peer is busy when it is asked first. librqbit alone never asks
    /// again, and the download stayed at 0%.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_magnet_asks_a_busy_peer_again() {
        let shared = tempfile::tempdir().unwrap();
        let (seeder, TestTorrent { hash, .. }) = seeder(shared.path(), false).await;

        // In front of the seeder: closes the first connection.
        let door = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let tracker = tracker(door.local_addr().unwrap().port(), u64::MAX).await;
        let behind = port_of(&seeder);
        tokio::spawn(async move {
            drop(door.accept().await.unwrap());
            loop {
                let (mut peer, _) = door.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut seeder = tokio::net::TcpStream::connect(("127.0.0.1", behind))
                        .await
                        .unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut peer, &mut seeder).await;
                });
            }
        });
        let magnet = format!("magnet:?xt=urn:btih:{hash}&tr={}/announce", tracker.uri());

        let dir = tempfile::tempdir().unwrap();
        let session = local_session(dir.path()).await;
        let rounds = [Duration::from_secs(2), Duration::from_secs(30)];
        let found = fetch_torrent(&session, &magnet, &rounds, &AtomicBool::new(false))
            .await
            .unwrap();
        let mut files = listed_files(&found).unwrap();
        files.sort();
        assert_eq!(
            files,
            [
                ("a.bin".to_string(), 100_000),
                ("b.bin".to_string(), 50_000)
            ]
        );
        session.stop().await;
        seeder.stop().await;
    }

    /// A DHT of one node, on this machine, that names one peer for everything.
    /// Returns its address.
    async fn dht_node(peer_port: u16) -> String {
        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = socket.local_addr().unwrap();
        tokio::spawn(async move {
            let mut query = [0; 2048];
            while let Ok((n, from)) = socket.recv_from(&mut query).await {
                // `1:t`, the length and `:` come before the transaction id.
                let Some(t) = query[..n].windows(3).rposition(|w| w == b"1:t") else {
                    continue;
                };
                let id = &query[t + 3..];
                let id = &id[..2 + usize::from(id[0] - b'0')];
                let mut answer = b"d1:rd2:id20:".to_vec();
                answer.extend([9; 20]);
                // It knows only itself.
                answer.extend(b"5:nodes26:");
                answer.extend([9; 20]);
                answer.extend([127, 0, 0, 1]);
                answer.extend(address.port().to_be_bytes());
                if query[..n].windows(9).any(|w| w == b"get_peers") {
                    answer.extend(b"5:token1:x6:valuesl6:");
                    answer.extend([127, 0, 0, 1]);
                    answer.extend(peer_port.to_be_bytes());
                    answer.push(b'e');
                }
                answer.extend(b"e1:t");
                answer.extend(id);
                answer.extend(b"1:y1:re");
                let _ = socket.send_to(&answer, from).await;
            }
        });
        address.to_string()
    }

    /// Where the download finds its peer, besides the tracker.
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Known {
        /// A magnet link: librqbit keeps the peers that sent the file list
        Magnet,
        /// A `.torrent` file and the DHT
        Dht,
        /// A `.torrent` file alone
        TrackerOnly,
        /// A private `.torrent` file; the DHT must not be asked
        Private,
    }

    /// Download from a single peer that sends a part and goes silent without
    /// closing. The tracker names it `answers` times and then finds the
    /// announces too frequent. Returns the time it took, the number of
    /// announces and the statistics.
    async fn download_from_a_silent_peer(
        known: Known,
        answers: u64,
        limits: Limits,
    ) -> (Duration, usize, Vec<TorrentStats>) {
        use std::sync::Mutex;
        use tokio::io::AsyncReadExt;
        let shared = tempfile::tempdir().unwrap();
        let (seeder, torrent) = seeder(shared.path(), known == Known::Private).await;

        // In front of the seeder: the first connection that gets 60 kB, so not
        // the one that asks for the file list, goes silent there.
        let door = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let door_port = door.local_addr().unwrap().port();
        let tracker = tracker(door_port, answers).await;
        let behind = port_of(&seeder);
        let silenced = Arc::new(AtomicBool::new(false));
        let done = silenced.clone();
        tokio::spawn(async move {
            loop {
                let (peer, _) = door.accept().await.unwrap();
                let done = done.clone();
                tokio::spawn(async move {
                    let seeder = tokio::net::TcpStream::connect(("127.0.0.1", behind))
                        .await
                        .unwrap();
                    let (mut from_peer, mut to_peer) = peer.into_split();
                    let (from_seeder, mut to_seeder) = seeder.into_split();
                    tokio::spawn(async move {
                        let _ = tokio::io::copy(&mut from_peer, &mut to_seeder).await;
                    });
                    let mut part = from_seeder.take(60_000);
                    let sent = tokio::io::copy(&mut part, &mut to_peer).await;
                    if sent.is_ok_and(|n| n == 60_000) && !done.swap(true, Ordering::Relaxed) {
                        std::future::pending::<()>().await;
                    }
                    let _ = tokio::io::copy(&mut part.into_inner(), &mut to_peer).await;
                });
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let node = dht_node(door_port).await;
        let options = |port| SessionOptions {
            dht: matches!(known, Known::Dht | Known::Private).then(|| librqbit::DhtSessionConfig {
                bootstrap_addrs: Some(vec![node.clone()]),
                port: None,
                persistence: None,
            }),
            ..local_options(port)
        };
        let session = session_on_free_port(dir.path(), &[0], options)
            .await
            .unwrap();
        let announce = format!("{}/announce", tracker.uri());
        let source = if known == Known::Magnet {
            format!("magnet:?xt=urn:btih:{}&tr={announce}", torrent.hash)
        } else {
            let file = dir.path().join("t.torrent");
            // `create_torrent` wrote no tracker: add it in front (bencode
            // wants the keys in order).
            let mut bytes = format!("d8:announce{}:{announce}", announce.len()).into_bytes();
            bytes.extend(&torrent.bytes[1..]);
            std::fs::write(&file, bytes).unwrap();
            file.to_string_lossy().into_owned()
        };
        let mut downloader = NativeTorrentDownloader::new(
            source,
            dir.path().to_string_lossy().into_owned(),
            true,
            ProxyConfig::default(),
            Optimizer::new(),
        );
        downloader.stall_limits = limits;
        let told: Arc<Mutex<Vec<TorrentStats>>> = Arc::default();
        let log = told.clone();
        downloader.stats_cb = Some(Arc::new(move |s| log.lock().unwrap().push(s)));

        let (handle, keeps_peers) = downloader.add_torrent(&session).await.unwrap();
        assert_eq!(keeps_peers, known == Known::Magnet);
        downloader.wait_for_metadata(&handle).await.unwrap();
        let ctx = LoopCtx {
            name: "t",
            file_infos: &downloader.extract_file_infos(&handle),
            selected: None,
            progress_bar: &indicatif::ProgressBar::hidden(),
            keeps_peers,
        };
        let start = Instant::now();
        let download = downloader.run_download_loop(&session, &handle, &ctx);
        tokio::time::timeout(Duration::from_secs(45), download)
            .await
            .expect("the download stayed stalled")
            .unwrap();
        let time = start.elapsed();
        assert!(silenced.load(Ordering::Relaxed));
        let announces = tracker.received_requests().await.unwrap().len();
        session.stop().await;
        seeder.stop().await;
        let told = std::mem::take(&mut *told.lock().unwrap());
        assert_eq!(told.last().unwrap().downloaded, 150_000);
        (time, announces, told)
    }

    /// A `.torrent` file that nobody has does not stay at 0% for ever: after
    /// the time without a byte it ends with an error of its own, which says
    /// that it may be tried again, and nothing in the folder is removed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_torrent_that_gets_no_data_gives_up() {
        let shared = tempfile::tempdir().unwrap();
        let (seeder, torrent) = seeder(shared.path(), false).await;
        // Nobody has it any more, and the file names no tracker.
        seeder.stop().await;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("mine.txt"), "mine").unwrap();
        let file = dir.path().join("t.torrent");
        std::fs::write(&file, &torrent.bytes).unwrap();
        let session = session_on_free_port(dir.path(), &[0], local_options)
            .await
            .unwrap();
        let mut downloader = NativeTorrentDownloader::new(
            file.to_string_lossy().into_owned(),
            dir.path().to_string_lossy().into_owned(),
            true,
            ProxyConfig::default(),
            Optimizer::new(),
        );
        downloader.stall_limits.give_up_after(3);
        let (handle, keeps_peers) = downloader.add_torrent(&session).await.unwrap();
        downloader.wait_for_metadata(&handle).await.unwrap();
        let ctx = LoopCtx {
            name: "t",
            file_infos: &downloader.extract_file_infos(&handle),
            selected: None,
            progress_bar: &indicatif::ProgressBar::hidden(),
            keeps_peers,
        };
        let download = downloader.run_download_loop(&session, &handle, &ctx);
        let error = tokio::time::timeout(Duration::from_secs(30), download)
            .await
            .expect("the download stayed at 0%")
            .unwrap_err();
        session.stop().await;

        let stalled = error.downcast_ref::<crate::torrent::Stalled>().unwrap();
        assert!(
            !stalled.has_data && (3..20).contains(&stalled.secs),
            "{stalled:?}"
        );
        let (code, retryable) = crate::runner::error_code(error.as_ref(), false);
        assert_eq!((code.as_str(), retryable), ("torrent_stalled", true));
        // The apps show the message as it is, and they have no options.
        let message = error.to_string();
        assert!(
            !message.contains("--") && message.contains(" s: "),
            "{message}"
        );
        assert!(message.ends_with("try again to continue."), "{message}");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("mine.txt")).unwrap(),
            "mine"
        );
        assert!(file.exists());

        // 0 waits for ever: the limits are off.
        let mut limits = Limits::default();
        limits.give_up_after(0);
        assert!(limits.give_up_empty.is_none() && limits.give_up.is_none());
    }

    /// librqbit waits for the silent peer; KGet connects to it again and says
    /// so meanwhile, although the tracker refuses to name it again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_peer_that_goes_silent_is_connected_to_again() {
        let limits = Limits {
            // Longer than TELL_AFTER, to see what is told.
            lost: Duration::from_secs(17),
            early: Duration::ZERO,
            ..Default::default()
        };
        let (_, announces, told) = download_from_a_silent_peer(Known::Magnet, 2, limits).await;
        // For the file list, for the download and after the restart.
        assert_eq!(announces, 3);
        assert_eq!(told[0].stall, Some(TorrentStall::Metadata));
        let waiting: Vec<_> = (told.iter())
            .filter(|s| s.stall == Some(TorrentStall::Waiting))
            .collect();
        assert!(!waiting.is_empty() && waiting[0].stalled_secs >= Some(15));
        let last = told.last().unwrap();
        assert_eq!((last.stall, last.stalled_secs), (None, None));
    }

    /// The same with a `.torrent` file, when the DHT names the peer.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_peer_that_the_dht_names_is_connected_to_again() {
        let limits = Limits {
            lost: Duration::from_secs(1),
            early: Duration::ZERO,
            ..Default::default()
        };
        let (time, announces, _) = download_from_a_silent_peer(Known::Dht, 1, limits).await;
        assert_eq!(announces, 2, "the start and one restart");
        assert!(time < limits.peer);
    }

    /// Without the DHT, only the tracker of a `.torrent` file knows its peers,
    /// and it does not name them again so soon. Then librqbit alone goes back
    /// to the peer; a restart would forget it for good.
    #[tokio::test(flavor = "multi_thread")]
    async fn peers_that_only_the_tracker_knows_are_not_forgotten() {
        let limits = Limits {
            lost: Duration::from_secs(1),
            first: Duration::from_secs(1),
            peer: Duration::from_secs(4),
            // The other rules must be enough.
            tracker: Duration::ZERO,
            early: Duration::ZERO,
            apart: Duration::from_secs(1),
            ..Default::default()
        };
        let (file, private) = tokio::join!(
            download_from_a_silent_peer(Known::TrackerOnly, 1, limits),
            download_from_a_silent_peer(Known::Private, 1, limits),
        );
        assert_eq!((file.1, private.1), (1, 1), "announces");
        assert!(file.0 > limits.peer && private.0 > limits.peer);
    }

    /// With nobody to ask, a magnet ends with an error instead of staying at
    /// 0% for good, after asking the tracker once per round.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_magnet_without_peers_gives_up_after_the_last_round() {
        let dir = tempfile::tempdir().unwrap();
        let session = local_session(dir.path()).await;
        // Takes the connection and never says a word.
        let mute = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let tracker = tracker(mute.local_addr().unwrap().port(), u64::MAX).await;
        let magnet = format!(
            "magnet:?xt=urn:btih:{}&tr={}/announce",
            "0".repeat(40),
            tracker.uri()
        );
        let rounds = [Duration::from_secs(1); 2];
        let error = fetch_torrent(&session, &magnet, &rounds, &AtomicBool::new(false))
            .await
            .err()
            .unwrap();
        assert!(error.to_string().contains("in 2 seconds"), "{error}");
        assert_eq!(tracker.received_requests().await.unwrap().len(), 2);

        let cancelled = fetch_torrent(&session, &magnet, &rounds, &AtomicBool::new(true)).await;
        assert!(matches!(
            cancelled.err().unwrap().downcast_ref(),
            Some(crate::KgetError::Cancelled)
        ));
        session.stop().await;
    }

    /// KGE-119: the moment librqbit has checked every byte on disk but is
    /// still Initializing. progress_bytes == total_bytes then, and the old
    /// fallback took that for a finished download.
    #[test]
    fn the_initial_check_is_not_a_finished_download() {
        let files: FileInfoList = vec![
            ("c_small.txt".into(), 100_000),
            ("b_big.bin".into(), 40_000_000),
            ("a_small.txt".into(), 100_000),
        ];
        let sel: BTreeSet<usize> = [2].into();
        let mut checking = stats(State::Initializing { paused: false }, Vec::new(), false);
        checking.progress_bytes = 40_200_000;
        checking.total_bytes = 40_200_000;
        // What the old loop computed: 40200000 of 40200000, "complete".
        let (downloaded, total) = calculate_progress(
            &files,
            &checking.file_progress,
            Some(&sel),
            (checking.progress_bytes, checking.total_bytes),
        );
        assert!(downloaded >= total && total > 0);
        assert!(!download_finished(&checking, &files, Some(&sel)));
        assert!(!download_finished(&checking, &files, None));
        // Even if librqbit said finished while initializing.
        checking.finished = true;
        assert!(!download_finished(&checking, &files, Some(&sel)));

        // Live with nothing downloaded yet (0 peers).
        let started = stats(State::Live, vec![0, 0, 0], false);
        assert!(!download_finished(&started, &files, Some(&sel)));
        // The neighbor's shared piece is not the chosen file.
        let neighbor = stats(State::Live, vec![0, 262_144, 0], false);
        assert!(!download_finished(&neighbor, &files, Some(&sel)));
        // The chosen file is complete.
        let done = stats(State::Live, vec![0, 262_144, 100_000], false);
        assert!(download_finished(&done, &files, Some(&sel)));
        assert!(!download_finished(&done, &files, None));
        // librqbit's verdict for a selection.
        let finished = stats(State::Live, vec![0, 0, 99_000], true);
        assert!(download_finished(&finished, &files, Some(&sel)));
        // A failed torrent is not a finished one.
        let failed = stats(State::Error, vec![100_000, 40_000_000, 100_000], true);
        assert!(!download_finished(&failed, &files, None));
        // Without per-file progress, only librqbit's verdict counts.
        assert!(!download_finished(
            &stats(State::Live, Vec::new(), false),
            &files,
            None
        ));
        assert!(download_finished(
            &stats(State::Paused, Vec::new(), true),
            &files,
            None
        ));
    }

    /// KGE-120: librqbit checking 40200000 of 40200000 bytes was shown as
    /// 100%, then the progress fell back to what was really downloaded.
    #[test]
    fn the_initial_check_is_reported_as_zero_percent() {
        use std::sync::Mutex;
        let files: FileInfoList = vec![
            ("c_small.txt".into(), 100_000),
            ("b_big.bin".into(), 40_000_000),
            ("a_small.txt".into(), 100_000),
        ];
        let sel: BTreeSet<usize> = [0, 2].into();
        let events: Arc<Mutex<Vec<String>>> = Arc::default();
        let mut dl = NativeTorrentDownloader::new(
            "magnet:?".into(),
            ".".into(),
            true,
            ProxyConfig::default(),
            Optimizer::default(),
        );
        let log = events.clone();
        dl.set_progress_callback(move |p| log.lock().unwrap().push(format!("progress {p}")));
        let log = events.clone();
        dl.set_status_callback(move |s| log.lock().unwrap().push(format!("status {s}")));
        let log = events.clone();
        dl.stats_cb = Some(Arc::new(move |s: TorrentStats| {
            let line = format!("stats {}/{}", s.downloaded, s.size);
            log.lock().unwrap().push(line);
        }));
        let bar = indicatif::ProgressBar::hidden();
        let ctx = LoopCtx {
            name: "t",
            file_infos: &files,
            selected: Some(&sel),
            progress_bar: &bar,
            keeps_peers: false,
        };
        let mut reported = Reported::default();
        let mut tick = |s: &librqbit::TorrentStats| {
            dl.report(s, &ctx, &mut reported);
            std::mem::take(&mut *events.lock().unwrap())
        };

        let mut checking = stats(State::Initializing { paused: false }, Vec::new(), false);
        checking.total_bytes = 40_200_000;
        checking.progress_bytes = 20_000_000;
        // The status comes last: frontends show the latest text.
        assert_eq!(
            tick(&checking),
            ["progress 0", "stats 0/200000", "status Checking files..."]
        );
        checking.progress_bytes = 40_200_000;
        assert!(tick(&checking).is_empty());
        assert_eq!(bar.position(), 0);

        // Half was already on disk. The status replaces "Checking files...".
        let resumed = tick(&stats(State::Live, vec![100_000, 262_144, 0], false));
        assert_eq!(resumed[..2], ["progress 0.5", "stats 100000/200000"]);
        assert!(resumed[2].starts_with("status t - 50.0%"), "{resumed:?}");
        let done = tick(&stats(State::Live, vec![100_000, 0, 100_000], true));
        assert_eq!(done[..2], ["progress 1", "stats 200000/200000"]);
    }

    /// The line and callbacks share these numbers.
    #[test]
    fn only_a_complete_download_is_100_percent_and_disk_content_is_not_speed() {
        let dl = NativeTorrentDownloader::new(
            "magnet:?".into(),
            ".".into(),
            true,
            ProxyConfig::default(),
            Optimizer::default(),
        );
        let size = 100_000_000_000;
        let files: FileInfoList = vec![("big.bin".into(), size)];
        let almost = stats(State::Live, vec![size - 1], false);
        let s = dl.compute_stats(&almost, &files, None, None);
        assert_eq!((s.progress_pct, s.speed), (99.9, 0.0));
        let done = stats(State::Live, vec![size], true);
        assert_eq!(
            dl.compute_stats(&done, &files, None, None).progress_pct,
            100.0
        );
    }

    #[test]
    fn progress_counts_only_selected_files() {
        let files: FileInfoList = vec![("a".into(), 100), ("b".into(), 50), ("c".into(), 10)];
        let done = [100, 25, 0];
        assert_eq!(calculate_progress(&files, &done, None, (0, 0)), (125, 160));
        let sel: BTreeSet<usize> = [1, 2].into();
        assert_eq!(
            calculate_progress(&files, &done, Some(&sel), (0, 0)),
            (25, 60)
        );
        assert_eq!(calculate_progress(&Vec::new(), &[], None, (7, 9)), (7, 9));
        assert_eq!(mibps_to_bps(1.0), 1_048_576);
    }

    #[test]
    fn eta_uses_integer_division() {
        assert_eq!(format_eta(119.0), "1m 59s");
        assert_eq!(format_eta(5.4), "5s");
        assert_eq!(format_eta(3_661.0), "1h 1m");
    }
}

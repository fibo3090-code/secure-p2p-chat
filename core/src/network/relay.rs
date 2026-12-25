//! Relay rendezvous with TCP hole punching and a bridged fallback.
//!
//! A host registers a random token; a joiner presents the same token. When both sides
//! are punch-capable, the server sends each the other's public endpoint (observed from
//! the control connection) plus self-reported LAN candidates, and the peers attempt a
//! TCP hole punch (`punch.rs`). Only if that fails does the server pair the two control
//! connections and forward the (end-to-end encrypted) session bytes.
//!
//! Wire compatibility: the control protocol is bincode enums with variants only ever
//! appended. A legacy peer gets the bridged path; a new client facing a legacy server
//! sees the dropped connection and re-registers in legacy mode.
//!
//! The token is rendezvous pairing, not authentication: either way the socket carries
//! the full handshake and TOFU, and the relay never holds key material.

use anyhow::{anyhow, bail, Result};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Mutex, OwnedSemaphorePermit, Semaphore};

use crate::core::{recv_packet_within, send_packet};
use crate::network::punch::{attempt_punch, parse_candidates, PunchRole, MAX_PUNCH_CANDIDATES};
use crate::network::ratelimit::{AddressSlot, AddressSlots, RateLimiter};

pub const RELAY_WAIT_TIMEOUT: Duration = Duration::from_secs(300);
const RELAY_TOKEN_BYTES: usize = 16;
/// How long a freshly accepted connection has to send its `Host`/`Join` frame, so a
/// peer that connects and never speaks cannot hold a task and socket forever.
const RELAY_HELLO_TIMEOUT: Duration = Duration::from_secs(15);
/// Most rendezvous slots held at once; each parks a task and a socket for up to
/// [`RELAY_WAIT_TIMEOUT`].
const MAX_PENDING_RENDEZVOUS: usize = 1024;
/// Waiting slots one address may hold at once (IPv6 counted per /64).
const MAX_PENDING_PER_ADDRESS: usize = 8;
/// Connections one address may open within [`RELAY_RATE_WINDOW`]; generous because a
/// client reconnects per rendezvous attempt.
const RELAY_MAX_CONNECTIONS_PER_IP: usize = 20;
const RELAY_RATE_WINDOW: Duration = Duration::from_secs(30);
/// Sockets the relay holds at once, waiting or bridged. The rate limit bounds how fast
/// they arrive, not how many stay; every bridge holds two for as long as it lasts.
const RELAY_MAX_CONNECTIONS: usize = 2048;
/// Sockets one address may hold at once (IPv6 counted per /64).
const RELAY_MAX_CONNECTIONS_PER_ADDRESS: usize = 32;
/// Largest control message. The biggest honest one lists a few candidate addresses;
/// it is read before the client has shown it knows any token.
const MAX_CONTROL_PACKET: usize = 8 * 1024;
/// How long the server waits for both punch outcomes before bridging. Must exceed the
/// client-side punch budget plus the selection grace.
const PUNCH_REPORT_TIMEOUT: Duration = Duration::from_secs(20);

/// How long a client whose punch succeeded waits for the server's verdict.
/// Longer than the server waits for the *other* side's report, so the verdict
/// always arrives first.
const PUNCH_VERDICT_TIMEOUT: Duration = Duration::from_secs(25);
/// Longest candidate string the server will forward (abuse guard).
const MAX_CANDIDATE_CHARS: usize = 64;

/// Set (non-empty) to disable hole punching and force the bridged relay path.
pub const NO_HOLEPUNCH_ENV: &str = "P2PEM_NO_HOLEPUNCH";

#[derive(Debug, Serialize, Deserialize)]
enum RelayRequest {
    /// Legacy (pre-punch) registrations: always bridged. Kept first, since bincode
    /// encodes the variant index.
    Host {
        token: String,
    },
    Join {
        token: String,
    },
    /// Punch-capable registrations (appended variants).
    HostV2 {
        token: String,
        punch: PunchCaps,
    },
    JoinV2 {
        token: String,
        punch: PunchCaps,
    },
}

/// What a punch-capable client reports about itself. The public endpoint is not
/// self-reported: the server observes it from the control connection, which is the
/// NAT mapping the punch reuses.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PunchCaps {
    /// LAN candidates as `ip:port`, already carrying the punch source port.
    local_addrs: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
enum RelayResponse {
    Waiting,
    Paired,
    Error(String),
    /// Both sides are punch-capable: try these candidates, then report a
    /// [`PunchOutcome`]. Appended variant.
    PunchStart {
        peer_public: String,
        peer_locals: Vec<String>,
    },
    /// Both sides reported a direct connection: use it. The server's verdict
    /// is the one that counts (NET-15) — a side whose own punch succeeded
    /// still takes the bridge when this is `Paired` instead. Appended
    /// variant; a client from before it never reads past its own success.
    PunchConfirmed,
}

/// Client → server report closing a punch round.
#[derive(Debug, Serialize, Deserialize)]
struct PunchOutcome {
    success: bool,
}

/// A socket's claim on the relay's connection limits, released on drop. It travels
/// with the socket: a joiner's stream outlives the task that accepted it.
struct RelaySlot {
    _permit: OwnedSemaphorePermit,
    _address: AddressSlot,
}

struct PendingRelay {
    created_at: Instant,
    /// Who registered it, keyed like the rate limiter (IPv6 per /64), so one
    /// address cannot hold the whole table (NET-07).
    owner: Option<std::net::IpAddr>,
    rendezvous_tx: oneshot::Sender<(TcpStream, Option<PunchCaps>, RelaySlot)>,
}

type PendingMap = Arc<Mutex<HashMap<String, PendingRelay>>>;

/// Where and how to meet a peer through a relay.
#[derive(Debug, Clone)]
pub struct RelayRoute {
    pub server: String,
    pub token: String,
    /// Always stay bridged: register without the punch capability, so neither
    /// side is sent the other's public or LAN address (PRIV-03). One side
    /// asking is enough, since the server only punches when both can.
    pub hide_address: bool,
}

/// How the rendezvous ended up connecting the two peers.
#[derive(Debug)]
enum RelayStream {
    /// Hole punch succeeded: a direct socket; the relay is out of the path.
    Direct(TcpStream),
    /// Bridged through the relay (legacy peers, punch failure, or punching disabled).
    Relayed(TcpStream),
}

pub fn generate_relay_token() -> String {
    let mut bytes = [0u8; RELAY_TOKEN_BYTES];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn punching_disabled_by_env() -> bool {
    std::env::var_os(NO_HOLEPUNCH_ENV).is_some_and(|v| !v.is_empty())
}

pub async fn run_relay_server(port: u16) -> Result<()> {
    run_relay_server_with_wait_timeout(port, RELAY_WAIT_TIMEOUT).await
}

/// [`run_relay_server`] with a caller-chosen rendezvous lifetime, so expiry is testable
/// without a five-minute wait. Production always uses [`RELAY_WAIT_TIMEOUT`].
pub async fn run_relay_server_with_wait_timeout(port: u16, wait_timeout: Duration) -> Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", port)).await?;
    tracing::info!("Relay server listening on port {}", port);
    serve_relay(listener, wait_timeout).await
}

/// Serve the rendezvous on a listener the caller already bound.
///
/// Taking the listener rather than a port is what lets a test bind
/// `127.0.0.1:0` and know the relay is listening the moment this is spawned:
/// the "pick a free port, release it, let the server bind it, sleep and hope"
/// pattern raced other tests for the port and slept on every run.
pub async fn serve_relay(listener: TcpListener, wait_timeout: Duration) -> Result<()> {
    let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
    // Same per-IP limit as the community server: every accepted socket parks a slot.
    let rate_limiter = Arc::new(Mutex::new(RateLimiter::with_limits(
        RELAY_MAX_CONNECTIONS_PER_IP,
        RELAY_RATE_WINDOW,
    )));
    let slots = Arc::new(Semaphore::new(RELAY_MAX_CONNECTIONS));
    let per_address = Arc::new(AddressSlots::default());

    loop {
        // A failed accept is almost always transient (EMFILE, peer gone); `?` would
        // take the rendezvous down for the life of the process.
        let (stream, addr) = match listener.accept().await {
            Ok(accepted) => {
                // Bridged bytes are someone's frames; see NET-04 in `framing.rs`.
                accepted.0.set_nodelay(true).ok();
                accepted
            }
            Err(e) => {
                tracing::warn!(error = %e, "relay accept failed; continuing to listen");
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            }
        };
        if rate_limiter.lock().await.check(addr.ip()) {
            tracing::warn!(%addr, "refusing relay connection: rate limit exceeded");
            continue;
        }
        let Ok(permit) = slots.clone().try_acquire_owned() else {
            tracing::warn!(%addr, "refusing relay connection: at the connection limit");
            continue;
        };
        let Some(address) = per_address.try_claim(addr.ip(), RELAY_MAX_CONNECTIONS_PER_ADDRESS)
        else {
            tracing::warn!(%addr, "refusing relay connection: too many from this address");
            continue;
        };
        let slot = RelaySlot {
            _permit: permit,
            _address: address,
        };
        tracing::info!("Relay client connected from {}", addr);
        let pending = pending.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_relay_connection(stream, pending, wait_timeout, slot).await {
                tracing::warn!("Relay connection failed: {}", e);
            }
        });
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn run_host_session_via_relay(
    route: &RelayRoute,
    privkey: rsa::PrivateKey,
    to_app_tx: tokio::sync::mpsc::UnboundedSender<crate::types::SessionEvent>,
    from_app_rx: tokio::sync::mpsc::UnboundedReceiver<crate::core::ProtocolMessage>,
    file_rx: tokio::sync::mpsc::Receiver<crate::core::ProtocolMessage>,
    confirm_rx: tokio::sync::mpsc::UnboundedReceiver<bool>,
    chat_id: uuid::Uuid,
    connection_password: Option<String>,
) -> Result<()> {
    let (mut stream, peer_label) = label_stream(host_on_relay(route).await?, &route.server);
    crate::network::session::run_host_session_over_stream(
        &mut stream,
        peer_label,
        privkey,
        to_app_tx,
        from_app_rx,
        file_rx,
        confirm_rx,
        chat_id,
        // The password gate applies on this path too (NET-11): it used to be
        // dropped, so anyone holding the token reached the safety-code prompt.
        connection_password,
    )
    .await
}

/// Wait on the relay for as long as the user keeps hosting. The relay itself drops a
/// waiting slot after [`RELAY_WAIT_TIMEOUT`], and the code the user had shared then
/// stopped working with nobody told; so the same code is registered again, as it is after
/// the relay restarts or the connection to it drops. Only a relay that never accepted the
/// code at all is an error.
async fn host_on_relay(route: &RelayRoute) -> Result<RelayStream> {
    let mut registered = false;
    let mut failures = 0u32;
    loop {
        // Bounded from this side too: a relay that vanished without closing the socket
        // would never report the end of the wait.
        let mut accepted = false;
        let attempt = tokio::time::timeout(
            RELAY_WAIT_TIMEOUT + RELAY_HELLO_TIMEOUT,
            connect_to_relay(route, true, &mut accepted),
        )
        .await;
        let error = match attempt {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => e,
            Err(_) => anyhow!("the relay went silent"),
        };
        // Only the relay's own answer says so. How long the attempt lasted does
        // not: one that is unreachable takes minutes to fail, and counted as
        // accepted it was retried for ever with nobody told.
        if accepted {
            registered = true;
            failures = 0;
        } else {
            failures += 1;
        }
        if !registered {
            return Err(error);
        }
        tracing::info!(%error, "registering the relay code again");
        tokio::time::sleep(Duration::from_secs(u64::from(failures.min(6)) * 5)).await;
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn run_client_session_via_relay(
    route: &RelayRoute,
    privkey: rsa::PrivateKey,
    to_app_tx: tokio::sync::mpsc::UnboundedSender<crate::types::SessionEvent>,
    from_app_rx: tokio::sync::mpsc::UnboundedReceiver<crate::core::ProtocolMessage>,
    file_rx: tokio::sync::mpsc::Receiver<crate::core::ProtocolMessage>,
    confirm_rx: tokio::sync::mpsc::UnboundedReceiver<bool>,
    chat_id: uuid::Uuid,
    connection_password: Option<String>,
) -> Result<()> {
    let (mut stream, peer_label) = label_stream(
        connect_to_relay(route, false, &mut false).await?,
        &route.server,
    );
    crate::network::session::run_client_session_over_stream(
        &mut stream,
        peer_label,
        privkey,
        to_app_tx,
        from_app_rx,
        file_rx,
        confirm_rx,
        chat_id,
        connection_password,
    )
    .await
}

/// `p2p:<addr>` for a punched direct socket, `relay:<server>` when bridged.
/// UIs key off these prefixes for the transport badge and toasts.
fn label_stream(stream: RelayStream, relay_server: &str) -> (TcpStream, String) {
    match stream {
        RelayStream::Direct(s) => {
            let label = s
                .peer_addr()
                .map(|a| format!("p2p:{a}"))
                .unwrap_or_else(|_| "p2p:unknown".to_string());
            (s, label)
        }
        RelayStream::Relayed(s) => (s, format!("relay:{relay_server}")),
    }
}

/// `accepted` is set once the relay has taken the code, whatever happens next.
async fn connect_to_relay(
    route: &RelayRoute,
    as_host: bool,
    accepted: &mut bool,
) -> Result<RelayStream> {
    let try_punch = !route.hide_address && !punching_disabled_by_env();
    connect_to_relay_with(&route.server, &route.token, as_host, try_punch, accepted).await
}

/// Errors from one registration attempt, split by whether legacy mode could help.
enum AttemptError {
    /// Dropped before any answer: a pre-punch relay that could not parse the request.
    LegacyServer(anyhow::Error),
    Fatal(anyhow::Error),
}

impl AttemptError {
    fn into_inner(self) -> anyhow::Error {
        match self {
            AttemptError::LegacyServer(e) | AttemptError::Fatal(e) => e,
        }
    }
}

async fn connect_to_relay_with(
    relay_server: &str,
    token: &str,
    as_host: bool,
    try_punch: bool,
    accepted: &mut bool,
) -> Result<RelayStream> {
    validate_token(token)?;
    let (host, port) = crate::util::parse_host_port(relay_server, Some(crate::PORT_DEFAULT))?;

    match relay_attempt(&host, port, token, as_host, try_punch, accepted).await {
        Ok(stream) => Ok(stream),
        Err(AttemptError::LegacyServer(e)) if try_punch => {
            tracing::info!(
                error = %e,
                "relay dropped the punch-capable registration; retrying in legacy mode"
            );
            relay_attempt(&host, port, token, as_host, false, accepted)
                .await
                .map_err(AttemptError::into_inner)
        }
        Err(e) => Err(e.into_inner()),
    }
}

async fn relay_attempt(
    host: &str,
    port: u16,
    token: &str,
    as_host: bool,
    try_punch: bool,
    accepted: &mut bool,
) -> Result<RelayStream, AttemptError> {
    // Reuse-enabled dial: the punch phase re-binds this connection's local port.
    let mut stream = crate::network::punch::connect_reusable(host, port)
        .await
        .map_err(AttemptError::Fatal)?;
    let local_port = stream
        .local_addr()
        .map(|a| a.port())
        .map_err(|e| AttemptError::Fatal(e.into()))?;

    let request = build_request(token, as_host, try_punch, local_port);
    send_relay_message(&mut stream, &request)
        .await
        .map_err(AttemptError::Fatal)?;

    let mut got_response = false;
    loop {
        let received = recv_relay_message::<RelayResponse>(&mut stream);
        let received = if got_response {
            received.await
        } else {
            // A relay answers at once; what is silent is not one.
            tokio::time::timeout(RELAY_HELLO_TIMEOUT, received)
                .await
                .map_err(|_| AttemptError::Fatal(anyhow!("The relay did not answer")))?
        };
        let response = match received {
            Ok(response) => {
                got_response = true;
                response
            }
            // A drop before any response means the server never understood the
            // registration; anything later is a real failure.
            Err(e) if !got_response && try_punch => return Err(AttemptError::LegacyServer(e)),
            Err(e) => return Err(AttemptError::Fatal(e)),
        };
        match response {
            RelayResponse::Waiting => *accepted = true,
            // Only ever an answer to our own punch report, read above.
            RelayResponse::PunchConfirmed => {
                return Err(AttemptError::Fatal(anyhow!(
                    "Relay confirmed a punch that was never attempted"
                )))
            }
            RelayResponse::Paired => {
                tracing::info!("Relay session paired (bridged) via {}:{}", host, port);
                return Ok(RelayStream::Relayed(stream));
            }
            RelayResponse::Error(message) => {
                return Err(AttemptError::Fatal(anyhow!(
                    "Relay refused connection: {}",
                    message
                )))
            }
            RelayResponse::PunchStart {
                peer_public,
                peer_locals,
            } => {
                let role = if as_host {
                    PunchRole::Host
                } else {
                    PunchRole::Joiner
                };
                let candidates = parse_candidates(&peer_public, &peer_locals);
                match attempt_punch(role, local_port, &candidates, token).await {
                    Ok(direct) => {
                        if send_relay_message(&mut stream, &PunchOutcome { success: true })
                            .await
                            .is_err()
                        {
                            // No server left to bridge through: the direct
                            // socket is the only path there is.
                            return Ok(RelayStream::Direct(direct));
                        }
                        // Our side succeeding is not enough: over a slow link
                        // the peer's half of the exchange can time out after
                        // ours completed, and then it is bridged — to us, if
                        // we stayed. So wait for the server's verdict (NET-15).
                        let verdict = tokio::time::timeout(
                            PUNCH_VERDICT_TIMEOUT,
                            recv_relay_message::<RelayResponse>(&mut stream),
                        )
                        .await;
                        if let Ok(Ok(RelayResponse::Paired)) = verdict {
                            tracing::info!(
                                "hole punch succeeded here but not for the peer; bridging"
                            );
                            drop(direct);
                            return Ok(RelayStream::Relayed(stream));
                        }
                        // `PunchConfirmed` — or a server from before it, which
                        // closes the control connection after a two-sided
                        // success and bridges (`Paired`) otherwise.
                        tracing::info!(
                            peer = %direct.peer_addr().map(|a| a.to_string()).unwrap_or_default(),
                            "hole punch succeeded; relay is out of the path"
                        );
                        return Ok(RelayStream::Direct(direct));
                    }
                    Err(e) => {
                        tracing::info!(error = %e, "hole punch failed; falling back to bridged relay");
                        send_relay_message(&mut stream, &PunchOutcome { success: false })
                            .await
                            .map_err(AttemptError::Fatal)?;
                        // The server answers with Paired and bridges.
                    }
                }
            }
        }
    }
}

fn build_request(token: &str, as_host: bool, try_punch: bool, local_port: u16) -> RelayRequest {
    let token = token.to_string();
    if !try_punch {
        return if as_host {
            RelayRequest::Host { token }
        } else {
            RelayRequest::Join { token }
        };
    }
    // LAN candidate: lets two peers behind the same NAT punch even without hairpinning.
    let mut local_addrs = Vec::new();
    if let Some(ip) = crate::util::primary_local_ipv4() {
        local_addrs.push(crate::util::format_host_port(&ip, local_port));
    }
    let punch = PunchCaps { local_addrs };
    if as_host {
        RelayRequest::HostV2 { token, punch }
    } else {
        RelayRequest::JoinV2 { token, punch }
    }
}

/// Turn on TCP keepalive for a bridged socket. A relayed chat may idle for hours, so
/// no inactivity timeout; but a half-open peer (slept, lost network, killed without
/// FIN) would pin `copy_bidirectional`, both sockets and the task forever. Failure to
/// set it is logged and ignored rather than refusing to bridge.
fn enable_keepalive(stream: &TcpStream, side: &str) {
    let keepalive = socket2::TcpKeepalive::new()
        .with_time(Duration::from_secs(60))
        .with_interval(Duration::from_secs(20));
    if let Err(e) = socket2::SockRef::from(stream).set_tcp_keepalive(&keepalive) {
        tracing::debug!(error = %e, side, "could not enable TCP keepalive on a bridged socket");
    }
}

async fn handle_relay_connection(
    mut stream: TcpStream,
    pending: PendingMap,
    wait_timeout: Duration,
    slot: RelaySlot,
) -> Result<()> {
    // Bounded, so a client that never speaks cannot hold this task open.
    let hello = tokio::time::timeout(
        RELAY_HELLO_TIMEOUT,
        recv_relay_message::<RelayRequest>(&mut stream),
    )
    .await
    .map_err(|_| {
        anyhow!(
            "relay client sent no request within {}s",
            RELAY_HELLO_TIMEOUT.as_secs()
        )
    })??;
    let (token, caps, is_host) = match hello {
        RelayRequest::Host { token } => (token, None, true),
        RelayRequest::Join { token } => (token, None, false),
        RelayRequest::HostV2 { token, punch } => (token, Some(sanitize_caps(punch)), true),
        RelayRequest::JoinV2 { token, punch } => (token, Some(sanitize_caps(punch)), false),
    };
    if is_host {
        // `slot` is held here until the bridge ends.
        host_flow(stream, pending, token, caps, wait_timeout).await
    } else {
        join_flow(stream, pending, token, caps, wait_timeout, slot).await
    }
}

/// Tell the client why it is refused, then fail with the same message.
async fn refuse(stream: &mut TcpStream, reason: &str) -> Result<()> {
    send_relay_message(stream, &RelayResponse::Error(reason.to_string())).await?;
    bail!("{reason}")
}

/// Bound peer-supplied candidate lists before forwarding them (the server never parses
/// them, so cap count and length).
fn sanitize_caps(mut caps: PunchCaps) -> PunchCaps {
    caps.local_addrs.retain(|a| a.len() <= MAX_CANDIDATE_CHARS);
    caps.local_addrs.truncate(MAX_PUNCH_CANDIDATES);
    caps
}

async fn host_flow(
    mut stream: TcpStream,
    pending: PendingMap,
    token: String,
    host_caps: Option<PunchCaps>,
    wait_timeout: Duration,
) -> Result<()> {
    validate_token(&token)?;
    let owner = stream
        .peer_addr()
        .ok()
        .map(|a| crate::network::ratelimit::limiter_key(a.ip()));

    let (rendezvous_tx, rendezvous_rx) = oneshot::channel();
    {
        let mut guard = pending.lock().await;
        // Sweep expired slots before deciding the map is full, or a burst of abandoned
        // hosts would lock out legitimate ones until their own timeouts fire.
        guard.retain(|_, entry| entry.created_at.elapsed() <= wait_timeout);
        if guard.len() >= MAX_PENDING_RENDEZVOUS {
            send_relay_message(
                &mut stream,
                &RelayResponse::Error("Relay is at capacity, try again shortly".to_string()),
            )
            .await?;
            bail!("relay rendezvous table is full ({MAX_PENDING_RENDEZVOUS} slots)");
        }
        // Every slot is held for the whole wait, so without a per-address
        // share a handful of addresses registering fresh tokens filled the
        // table and every honest host was told the relay was at capacity.
        if owner.is_some()
            && guard.values().filter(|e| e.owner == owner).count() >= MAX_PENDING_PER_ADDRESS
        {
            return refuse(
                &mut stream,
                "Too many rendezvous waiting from your address, try again shortly",
            )
            .await;
        }
        // This answer reveals whether a token is registered, but so does `Waiting`:
        // registering is the observable difference. Token entropy and
        // `validate_token` are what bound guessing.
        if guard.contains_key(&token) {
            return refuse(&mut stream, "Relay token already in use").await;
        }
        guard.insert(
            token.clone(),
            PendingRelay {
                created_at: Instant::now(),
                owner,
                rendezvous_tx,
            },
        );
    }

    send_relay_message(&mut stream, &RelayResponse::Waiting).await?;

    let waiting_since = Instant::now();
    // A waiting host sends nothing until it is paired, so anything readable on
    // its stream — EOF above all — means it has gone. Without watching for
    // that, a host that closed (restart, sleep, network change) kept its token
    // for the whole wait and its own reconnect was refused "already in use"
    // (NET-06).
    let mut probe = [0u8; 1];
    let waited = tokio::select! {
        waited = tokio::time::timeout(wait_timeout, rendezvous_rx) => waited,
        _ = stream.peek(&mut probe) => {
            pending.lock().await.remove(&token);
            bail!("relay host left while waiting");
        }
    };
    let (mut peer_stream, joiner_caps, _joiner_slot) = match waited {
        Ok(Ok(paired)) => paired,
        // The sender went away unpaired: the joiner's task dropped, or a sweep
        // removed our aged-out slot (the timeout by another route). Free the
        // slot and say which, so an expiry is not mistaken for a broken relay.
        Ok(Err(_)) => {
            release_dead_slot(&pending, &token).await;
            let reason = if waiting_since.elapsed() >= wait_timeout {
                "Relay wait timed out"
            } else {
                "Relay joiner dropped before pairing"
            };
            return refuse(&mut stream, reason).await;
        }
        Err(_) => {
            release_dead_slot(&pending, &token).await;
            return refuse(&mut stream, "Relay wait timed out").await;
        }
    };

    // Punch only when both sides are punch-capable; any hiccup degrades to the bridge.
    if let (Some(host_caps), Some(joiner_caps)) = (host_caps, joiner_caps) {
        match coordinate_punch(&mut stream, &mut peer_stream, host_caps, joiner_caps).await {
            Ok(true) => {
                tracing::info!("Relay peers hole punched a direct connection");
                // Best-effort: a client that does not hear it treats the
                // closing control connection the same way.
                let _ = send_relay_message(&mut stream, &RelayResponse::PunchConfirmed).await;
                let _ = send_relay_message(&mut peer_stream, &RelayResponse::PunchConfirmed).await;
                return Ok(());
            }
            Ok(false) => tracing::debug!("Hole punch failed on at least one side; bridging"),
            Err(e) => tracing::debug!(error = %e, "Punch coordination failed; bridging"),
        }
    }

    send_relay_message(&mut stream, &RelayResponse::Paired).await?;
    send_relay_message(&mut peer_stream, &RelayResponse::Paired).await?;
    // A peer that vanishes without closing would otherwise pin this task forever.
    enable_keepalive(&stream, "host");
    enable_keepalive(&peer_stream, "joiner");
    copy_bidirectional(&mut stream, &mut peer_stream).await?;
    Ok(())
}

/// Release a host's rendezvous slot once its wait is over, but only if it is still a
/// dead slot (receiver gone). A sweep may already have removed it and the same token
/// been registered again by a retrying host, whose live slot must survive.
async fn release_dead_slot(pending: &PendingMap, token: &str) {
    let mut guard = pending.lock().await;
    if guard
        .get(token)
        .is_some_and(|slot| slot.rendezvous_tx.is_closed())
    {
        guard.remove(token);
    }
}

async fn join_flow(
    mut stream: TcpStream,
    pending: PendingMap,
    token: String,
    joiner_caps: Option<PunchCaps>,
    wait_timeout: Duration,
    slot: RelaySlot,
) -> Result<()> {
    validate_token(&token)?;
    let pending_entry = {
        let mut guard = pending.lock().await;
        match guard.remove(&token) {
            Some(entry) => entry,
            None => return refuse(&mut stream, "Unknown relay token").await,
        }
    };
    if pending_entry.created_at.elapsed() > wait_timeout {
        return refuse(&mut stream, "Relay token expired").await;
    }

    // Acknowledge before handing the socket over: only a legacy relay (which cannot
    // parse `JoinV2`) stays silent, so the joiner falls back to legacy mode solely in
    // that case and not when the host vanished at the handoff.
    send_relay_message(&mut stream, &RelayResponse::Waiting).await?;

    pending_entry
        .rendezvous_tx
        .send((stream, joiner_caps, slot))
        .map_err(|_| anyhow!("Relay host is no longer available"))?;
    Ok(())
}

/// Hand each peer the other's endpoints, then wait for both outcome reports.
/// `Ok(true)` means both confirmed a direct connection; anything else means bridge.
async fn coordinate_punch(
    host: &mut TcpStream,
    joiner: &mut TcpStream,
    host_caps: PunchCaps,
    joiner_caps: PunchCaps,
) -> Result<bool> {
    let host_public = host.peer_addr()?.to_string();
    let joiner_public = joiner.peer_addr()?.to_string();

    send_relay_message(
        host,
        &RelayResponse::PunchStart {
            peer_public: joiner_public,
            peer_locals: joiner_caps.local_addrs,
        },
    )
    .await?;
    send_relay_message(
        joiner,
        &RelayResponse::PunchStart {
            peer_public: host_public,
            peer_locals: host_caps.local_addrs,
        },
    )
    .await?;

    let outcomes = tokio::time::timeout(PUNCH_REPORT_TIMEOUT, async {
        tokio::try_join!(
            recv_relay_message::<PunchOutcome>(host),
            recv_relay_message::<PunchOutcome>(joiner),
        )
    })
    .await;
    match outcomes {
        Ok(Ok((host_outcome, joiner_outcome))) => {
            Ok(host_outcome.success && joiner_outcome.success)
        }
        Ok(Err(e)) => Err(e.context("a peer vanished during the punch phase")),
        Err(_) => Err(anyhow!("timed out waiting for punch outcome reports")),
    }
}

fn validate_token(token: &str) -> Result<()> {
    if token.len() != RELAY_TOKEN_BYTES * 2 || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!(
            "Relay token must be {} hex characters",
            RELAY_TOKEN_BYTES * 2
        );
    }
    Ok(())
}

async fn send_relay_message<T: Serialize>(stream: &mut TcpStream, value: &T) -> Result<()> {
    let payload = bincode::serialize(value)?;
    send_packet(stream, &payload).await?;
    Ok(())
}

async fn recv_relay_message<T: for<'de> Deserialize<'de>>(stream: &mut TcpStream) -> Result<T> {
    let payload = recv_packet_within(stream, MAX_CONTROL_PACKET).await?;
    crate::util::decode_exact(&payload)
}

#[cfg(test)]
mod tests {

    /// A finished host releases only its own rendezvous slot. Removing by token
    /// alone deleted a slot that a new host had registered with the same token
    /// after the old one expired, leaving that host unreachable.
    #[tokio::test]
    async fn a_finished_wait_releases_only_a_dead_slot() {
        let pending: PendingMap = Arc::new(Mutex::new(HashMap::new()));
        let token = "ab".repeat(RELAY_TOKEN_BYTES);

        // A live host is waiting on this token (it holds the receiver).
        let (tx, live_rx) = oneshot::channel();
        pending.lock().await.insert(
            token.clone(),
            PendingRelay {
                created_at: Instant::now(),
                owner: None,
                rendezvous_tx: tx,
            },
        );
        release_dead_slot(&pending, &token).await;
        assert!(
            pending.lock().await.contains_key(&token),
            "a waiting host's slot was released by somebody else's timeout"
        );

        // Once nobody waits on it, the slot is dead and is released.
        drop(live_rx);
        release_dead_slot(&pending, &token).await;
        assert!(!pending.lock().await.contains_key(&token));
    }

    use super::*;
    use crate::core::recv_packet;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::task::JoinHandle;

    async fn start_relay() -> String {
        start_relay_with_wait(RELAY_WAIT_TIMEOUT).await
    }

    fn spawn_connect(
        relay: &str,
        token: &str,
        as_host: bool,
        punch: bool,
    ) -> JoinHandle<Result<RelayStream>> {
        let (relay, token) = (relay.to_string(), token.to_string());
        tokio::spawn(async move {
            connect_to_relay_with(&relay, &token, as_host, punch, &mut false).await
        })
    }

    /// Register a host, give it `delay`, then a joiner; returns both outcomes.
    async fn pair(
        relay: &str,
        token: &str,
        host_punch: bool,
        join_punch: bool,
        delay: Duration,
    ) -> (Result<RelayStream>, Result<RelayStream>) {
        let host = spawn_connect(relay, token, true, host_punch);
        tokio::time::sleep(delay).await;
        let join = spawn_connect(relay, token, false, join_punch);
        (host.await.unwrap(), join.await.unwrap())
    }

    async fn exchange_ping_pong(host: RelayStream, join: RelayStream) {
        let (mut host_stream, _) = label_stream(host, "test");
        let (mut join_stream, _) = label_stream(join, "test");
        host_stream.write_all(b"ping").await.unwrap();
        let mut buf = [0u8; 4];
        join_stream.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"ping");
        join_stream.write_all(b"pong").await.unwrap();
        host_stream.read_exact(&mut buf).await.unwrap();
        assert_eq!(&buf, b"pong");
    }

    /// (host punch-capable, joiner punch-capable, expect a direct socket). A mixed
    /// pair must not start a punch phase the legacy joiner cannot understand.
    #[tokio::test]
    async fn peers_pair_direct_or_bridged_by_capability() {
        let relay = start_relay().await;
        for (host_punch, join_punch, direct) in [
            (false, false, false),
            (true, true, true),
            (true, false, false),
        ] {
            let token = generate_relay_token();
            let delay = Duration::from_millis(100);
            let (host, join) = pair(&relay, &token, host_punch, join_punch, delay).await;
            let (host, join) = (host.unwrap(), join.unwrap());
            for stream in [&host, &join] {
                assert_eq!(
                    matches!(stream, RelayStream::Direct(_)),
                    direct,
                    "host punch {host_punch}, joiner punch {join_punch}: {stream:?}"
                );
            }
            exchange_ping_pong(host, join).await;
        }
    }

    /// NET-15: the two sides decide their punch outcome separately, so they
    /// can disagree. Over an RTT above the host's 3 s selection grace, the
    /// joiner ACKs and succeeds while the host's wait for that ACK times out.
    /// The joiner used to leave on its direct socket at once, and the server
    /// then bridged the host to the joiner's closed control connection: both
    /// sessions failed where a bridged one would have worked. Whatever they
    /// end up on, the two sides must agree, and bytes must flow.
    #[tokio::test]
    async fn a_split_punch_verdict_leaves_both_peers_on_the_same_path() {
        use crate::network::punch::test_hooks::{Fault, FAULT};
        let relay_addr = start_relay().await;
        let token = generate_relay_token();
        *FAULT.lock().unwrap() = Some(Fault {
            token: token.clone(),
            budget: Duration::from_millis(1500),
            joiner_ack_delay: Duration::from_millis(3500),
        });

        let host_task = tokio::spawn({
            let relay_addr = relay_addr.clone();
            let token = token.clone();
            async move { connect_to_relay_with(&relay_addr, &token, true, true, &mut false).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        let join_task = tokio::spawn({
            let relay_addr = relay_addr.clone();
            let token = token.clone();
            async move { connect_to_relay_with(&relay_addr, &token, false, true, &mut false).await }
        });

        let host = host_task.await.unwrap().unwrap();
        let join = join_task.await.unwrap().unwrap();
        assert_eq!(
            matches!(host, RelayStream::Direct(_)),
            matches!(join, RelayStream::Direct(_)),
            "split verdict: host {host:?}, joiner {join:?}"
        );
        exchange_ping_pong(host, join).await;
    }

    /// Start a relay whose rendezvous slots expire almost immediately, so the
    /// expiry paths can be exercised without a five-minute test.
    async fn start_relay_with_wait(wait: Duration) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr").to_string();
        tokio::spawn(serve_relay(listener, wait));
        addr
    }

    /// A joiner presenting a token nobody is hosting must be told so, promptly.
    /// Answering nothing would leave the client hanging on a typo.
    #[tokio::test]
    async fn an_unknown_token_is_refused() {
        let relay_addr = start_relay().await;
        let err = connect_to_relay_with(
            &relay_addr,
            &generate_relay_token(),
            false,
            true,
            &mut false,
        )
        .await
        .expect_err("joining a token nobody hosted must fail");
        assert!(
            err.to_string().contains("Unknown relay token"),
            "the error should say what was wrong: {err}"
        );
    }

    /// A second host would otherwise replace the first and steal whoever joins next.
    #[tokio::test]
    async fn a_token_cannot_be_hosted_twice_at_once() {
        let relay_addr = start_relay().await;
        let token = generate_relay_token();
        let first = spawn_connect(&relay_addr, &token, true, true);
        tokio::time::sleep(Duration::from_millis(150)).await;

        let err = connect_to_relay_with(&relay_addr, &token, true, true, &mut false)
            .await
            .expect_err("the second host must be refused");
        assert!(
            err.to_string().contains("already in use"),
            "the error should say why: {err}"
        );
        first.abort();
    }

    /// NET-06: a host that goes away while waiting (app restart, laptop
    /// sleep, network change) used to keep its token for the full wait —
    /// the relay did not read the waiting host's stream, so it never noticed
    /// — and the host's own reconnect with the same token (contacts store it)
    /// was refused "already in use" for up to five minutes.
    #[tokio::test]
    async fn a_host_that_left_while_waiting_frees_its_token_at_once() {
        let relay_addr = start_relay().await;
        let token = generate_relay_token();
        let first = tokio::spawn({
            let (relay_addr, token) = (relay_addr.clone(), token.clone());
            async move { connect_to_relay_with(&relay_addr, &token, true, false, &mut false).await }
        });
        tokio::time::sleep(Duration::from_millis(150)).await;
        first.abort(); // the host's socket closes
        let _ = first.await;
        tokio::time::sleep(Duration::from_millis(150)).await;

        let second = tokio::spawn({
            let (relay_addr, token) = (relay_addr.clone(), token.clone());
            async move { connect_to_relay_with(&relay_addr, &token, true, false, &mut false).await }
        });
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(
            !second.is_finished(),
            "the returning host was refused: {:?}",
            second.await.unwrap().err()
        );
        // And it is the one a joiner now reaches.
        let join = connect_to_relay_with(&relay_addr, &token, false, false, &mut false)
            .await
            .expect("the joiner pairs with the returning host");
        let host = second.await.unwrap().expect("host paired");
        exchange_ping_pong(host, join).await;
    }

    /// One address may hold only so many sockets, waiting or not, and a socket that
    /// closes gives its place back. Both halves of a pairing count until it ends.
    #[tokio::test]
    async fn sockets_per_address_are_capped_and_released() {
        let per_address = Arc::new(AddressSlots::default());
        let slots = Arc::new(Semaphore::new(2));
        let slot = || {
            Some(RelaySlot {
                _permit: slots.clone().try_acquire_owned().ok()?,
                _address: per_address.try_claim("203.0.113.7".parse().unwrap(), 2)?,
            })
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let pending: PendingMap = Arc::default();
        let token = generate_relay_token();
        let mut clients = Vec::new();
        for request in [
            RelayRequest::Host {
                token: token.clone(),
            },
            RelayRequest::Join { token },
        ] {
            let mut client = TcpStream::connect(addr).await.unwrap();
            let (server, _) = listener.accept().await.unwrap();
            let wait = Duration::from_secs(30);
            tokio::spawn(handle_relay_connection(
                server,
                pending.clone(),
                wait,
                slot().unwrap(),
            ));
            send_relay_message(&mut client, &request).await.unwrap();
            recv_relay_message::<RelayResponse>(&mut client)
                .await
                .unwrap();
            clients.push(client);
        }
        let paired = recv_relay_message::<RelayResponse>(&mut clients[0]).await;
        assert!(matches!(paired, Ok(RelayResponse::Paired)), "{paired:?}");
        // The joiner's own task is over; its socket, now in the bridge, still counts.
        assert!(slot().is_none());
        drop(clients);
        tokio::time::timeout(Duration::from_secs(10), async {
            while slots.available_permits() < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("a finished bridge releases both places");
        assert!(slot().is_some());
    }

    /// The control exchange is read before a client has shown it knows any token, so
    /// it takes neither large frames nor bytes after the message.
    #[tokio::test]
    async fn oversized_or_padded_control_messages_are_refused() {
        let join = RelayRequest::Join {
            token: generate_relay_token(),
        };
        let exact = bincode::serialize(&join).unwrap();
        let padded = [&exact[..], b"junk"].concat();
        for (payload, accepted) in [
            (exact, true),
            (padded, false),
            (vec![0; MAX_CONTROL_PACKET + 1], false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let mut client = TcpStream::connect(listener.local_addr().unwrap())
                .await
                .unwrap();
            let (mut server, _) = listener.accept().await.unwrap();
            send_packet(&mut client, &payload).await.unwrap();
            let got = recv_relay_message::<RelayRequest>(&mut server).await;
            assert_eq!(got.is_ok(), accepted, "{} bytes", payload.len());
        }
    }

    /// Register `token` as a host from `source`, returning the relay's answer.
    async fn register_from(
        relay_addr: &str,
        source: std::net::Ipv4Addr,
        token: &str,
    ) -> (TcpStream, RelayResponse) {
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind((source, 0).into()).unwrap();
        let mut stream = socket.connect(relay_addr.parse().unwrap()).await.unwrap();
        send_relay_message(
            &mut stream,
            &RelayRequest::Host {
                token: token.to_string(),
            },
        )
        .await
        .unwrap();
        let answer = recv_relay_message::<RelayResponse>(&mut stream)
            .await
            .unwrap();
        (stream, answer)
    }

    /// NET-07: every pending slot is held for the whole wait, so one address
    /// registering fresh tokens could fill the table and every honest host
    /// got "at capacity". One address now has a bounded share of it — and the
    /// cap is per address, so it does not lock everyone else out.
    // It simulates several source addresses by binding 127.0.0.2, 127.0.0.3, …,
    // which Linux routes on loopback and macOS does not configure (bind fails
    // with EADDRNOTAVAIL). Linux CI runs it; elsewhere it is reported ignored
    // rather than passing without checking anything.
    #[cfg_attr(
        target_os = "macos",
        ignore = "macOS only configures 127.0.0.1 on loopback"
    )]
    #[tokio::test]
    async fn one_address_cannot_hold_more_than_its_share_of_waiting_slots() {
        let relay_addr = start_relay().await;
        let busy = std::net::Ipv4Addr::new(127, 0, 0, 1);
        let mut held = Vec::new();
        for _ in 0..MAX_PENDING_PER_ADDRESS {
            let (stream, answer) = register_from(&relay_addr, busy, &generate_relay_token()).await;
            assert!(
                matches!(answer, RelayResponse::Waiting),
                "refused under the cap: {answer:?}"
            );
            held.push(stream);
        }
        let (_, answer) = register_from(&relay_addr, busy, &generate_relay_token()).await;
        assert!(
            matches!(&answer, RelayResponse::Error(e) if e.contains("Too many")),
            "an address held more than its share: {answer:?}"
        );
        // Someone else is still served.
        let (_, answer) = register_from(
            &relay_addr,
            std::net::Ipv4Addr::new(127, 0, 0, 2),
            &generate_relay_token(),
        )
        .await;
        assert!(
            matches!(answer, RelayResponse::Waiting),
            "another address was locked out: {answer:?}"
        );
        drop(held);
    }

    /// A stale token is refused rather than handed a host that gave up, and the
    /// host's own wait ends instead of parking forever.
    #[tokio::test]
    async fn an_expired_token_no_longer_pairs() {
        let relay_addr = start_relay_with_wait(Duration::from_millis(300)).await;
        let token = generate_relay_token();
        let host = spawn_connect(&relay_addr, &token, true, true);
        tokio::time::sleep(Duration::from_millis(900)).await;

        let err = connect_to_relay_with(&relay_addr, &token, false, true, &mut false)
            .await
            .expect_err("an expired token must not pair");
        let msg = err.to_string();
        assert!(
            msg.contains("expired") || msg.contains("Unknown relay token"),
            "the joiner should be refused, got: {msg}"
        );

        let host_result = tokio::time::timeout(Duration::from_secs(5), host)
            .await
            .expect("the host's wait must time out on its own");
        assert!(host_result.expect("host task").is_err());
    }

    /// The token is released once its peers are joined, so the reconnect that
    /// follows every dropped connection can reuse it.
    #[tokio::test]
    async fn a_token_can_be_reused_once_its_pairing_is_over() {
        let relay_addr = start_relay().await;
        let token = generate_relay_token();
        let delay = Duration::from_millis(100);
        for round in 0..2 {
            let (host, join) = pair(&relay_addr, &token, false, false, delay).await;
            let host = host.unwrap_or_else(|e| panic!("round {round} host: {e}"));
            let join = join.unwrap_or_else(|e| panic!("round {round} joiner: {e}"));
            exchange_ping_pong(host, join).await;
            // Dropping both ends releases the bridge before the next round.
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Several pairings share one relay; each must reach its own partner.
    #[tokio::test]
    async fn concurrent_pairings_do_not_cross() {
        let relay_addr = start_relay().await;
        let tasks: Vec<_> = (0..4)
            .map(|i| {
                let relay_addr = relay_addr.clone();
                tokio::spawn(async move {
                    let token = generate_relay_token();
                    let delay = Duration::from_millis(100);
                    let (host, join) = pair(&relay_addr, &token, false, false, delay).await;
                    let (mut host_stream, _) = label_stream(host.expect("host pairs"), "test");
                    let (mut join_stream, _) = label_stream(join.expect("joiner pairs"), "test");
                    let payload = format!("pair-{i}");
                    host_stream.write_all(payload.as_bytes()).await.unwrap();
                    let mut buf = vec![0u8; payload.len()];
                    join_stream.read_exact(&mut buf).await.unwrap();
                    assert_eq!(
                        String::from_utf8(buf).unwrap(),
                        payload,
                        "pair {i} received another pair's bytes"
                    );
                })
            })
            .collect();
        for t in tasks {
            t.await.expect("pair task");
        }
    }

    /// The pre-punch relay server: only the legacy variants exist, so a V2 request
    /// fails to deserialize and the connection drops without a response.
    mod legacy_server {
        use super::*;

        #[derive(Serialize, Deserialize)]
        enum LegacyRequest {
            Host { token: String },
            Join { token: String },
        }

        #[derive(Serialize, Deserialize)]
        enum LegacyResponse {
            Waiting,
            Paired,
            Error(String),
        }

        pub async fn run(listener: TcpListener) -> Result<()> {
            let pending: Arc<Mutex<HashMap<String, oneshot::Sender<TcpStream>>>> =
                Arc::new(Mutex::new(HashMap::new()));
            loop {
                let (mut stream, _) = listener.accept().await?;
                let pending = pending.clone();
                tokio::spawn(async move {
                    let payload = recv_packet(&mut stream).await?;
                    let request: LegacyRequest = bincode::deserialize(&payload)?;
                    match request {
                        LegacyRequest::Host { token } => {
                            let (tx, rx) = oneshot::channel();
                            pending.lock().await.insert(token, tx);
                            let waiting = bincode::serialize(&LegacyResponse::Waiting)?;
                            send_packet(&mut stream, &waiting).await?;
                            let mut peer: TcpStream = rx.await?;
                            let paired = bincode::serialize(&LegacyResponse::Paired)?;
                            send_packet(&mut stream, &paired).await?;
                            send_packet(&mut peer, &paired).await?;
                            copy_bidirectional(&mut stream, &mut peer).await?;
                        }
                        LegacyRequest::Join { token } => {
                            if let Some(tx) = pending.lock().await.remove(&token) {
                                let _ = tx.send(stream);
                            }
                        }
                    }
                    anyhow::Ok(())
                });
            }
        }
    }

    /// A punch-capable registration dropped by an old server is silently retried in
    /// legacy mode and still pairs.
    #[tokio::test]
    async fn new_clients_fall_back_against_a_legacy_server() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let relay_addr = listener.local_addr().expect("addr").to_string();
        tokio::spawn(legacy_server::run(listener));
        let token = generate_relay_token();

        let (host, join) = pair(&relay_addr, &token, true, true, Duration::from_millis(150)).await;
        let host = host.expect("host legacy fallback");
        let join = join.expect("joiner legacy fallback");
        assert!(matches!(host, RelayStream::Relayed(_)));
        assert!(matches!(join, RelayStream::Relayed(_)));
        exchange_ping_pong(host, join).await;
    }

    /// A token is exactly `2 × RELAY_TOKEN_BYTES` hex digits; anything else is
    /// refused before it reaches the pairing table.
    #[test]
    fn only_a_full_length_hex_token_is_accepted() {
        let good = "ab".repeat(RELAY_TOKEN_BYTES);
        assert!(validate_token(&good).is_ok());
        assert!(validate_token(&good.to_uppercase()).is_ok());
        for bad in [
            String::new(),
            good[1..].to_string(),
            format!("{good}a"),
            format!("{}zz", &good[2..]),
            format!("{}--", &good[2..]),
        ] {
            assert!(validate_token(&bad).is_err(), "accepted {bad:?}");
        }
    }

    /// Candidates the relay forwards are bounded in length and in number.
    #[test]
    fn forwarded_candidates_are_bounded() {
        let at_limit = "1".repeat(MAX_CANDIDATE_CHARS);
        let caps = sanitize_caps(PunchCaps {
            local_addrs: std::iter::once("2".repeat(MAX_CANDIDATE_CHARS + 1))
                .chain(std::iter::repeat_n(at_limit.clone(), 20))
                .collect(),
        });
        assert_eq!(
            caps.local_addrs,
            vec![at_limit; crate::network::punch::MAX_PUNCH_CANDIDATES]
        );
    }

    /// The code a user shared keeps working while they wait, past the relay's own
    /// limit on one registration.
    #[tokio::test]
    async fn a_waiting_host_outlives_the_relays_slot() {
        let relay = start_relay_with_wait(Duration::from_millis(300)).await;
        let token = generate_relay_token();
        let host = {
            let (relay, token) = (relay.clone(), token.clone());
            let route = RelayRoute {
                server: relay,
                token,
                hide_address: false,
            };
            tokio::spawn(async move { host_on_relay(&route).await })
        };
        // Several of the relay's waits later.
        tokio::time::sleep(Duration::from_millis(1100)).await;
        let mut joined = None;
        for _ in 0..40 {
            // Between two registrations the code is unknown for an instant.
            if let Ok(s) = connect_to_relay_with(&relay, &token, false, false, &mut false).await {
                joined = Some(s);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(joined.is_some(), "the shared code stopped working");
        tokio::time::timeout(Duration::from_secs(5), host)
            .await
            .expect("the host never paired")
            .unwrap()
            .unwrap();
    }

    /// A relay that never takes the code is an error to report, however long it
    /// takes to fail: "slow to fail" used to count as "accepted", and the app
    /// said it was hosting for ever.
    #[tokio::test(start_paused = true)]
    async fn a_relay_that_never_answers_is_reported() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let route = RelayRoute {
            server: listener.local_addr().unwrap().to_string(),
            token: generate_relay_token(),
            hide_address: true,
        };
        let held = tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok(accepted) = listener.accept().await {
                open.push(accepted);
            }
        });
        let outcome = tokio::time::timeout(Duration::from_secs(3600), host_on_relay(&route)).await;
        let error = outcome.expect("still hosting").unwrap_err().to_string();
        assert!(error.contains("did not answer"), "{error}");
        held.abort();
    }

    /// Bridged sockets carry TCP keepalive, so a peer that vanished without a
    /// FIN does not hold its half of the bridge for ever.
    #[tokio::test]
    async fn bridged_sockets_have_keepalive_on() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        assert!(!socket2::SockRef::from(&stream).keepalive().unwrap());
        enable_keepalive(&stream, "test");
        assert!(socket2::SockRef::from(&stream).keepalive().unwrap());
    }

    /// A relay that answered and then dropped the connection is a failure, not
    /// an old relay: only silence before any answer means "retry without
    /// punching". Retrying on any drop re-registered with a server that had
    /// already understood the request.
    #[tokio::test]
    async fn a_relay_that_answered_then_dropped_is_not_retried_as_legacy() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = accepted.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = recv_packet(&mut stream).await;
                let _ = send_relay_message(&mut stream, &RelayResponse::Waiting).await;
                // ... and hang up.
            }
        });
        let token = "ab".repeat(RELAY_TOKEN_BYTES);
        let result = connect_to_relay_with(&addr.to_string(), &token, true, true, &mut false).await;
        assert!(result.is_err());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            accepted.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "the client retried a relay that had answered"
        );
    }
}

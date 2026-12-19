//! mosh's UDP side: the loop that runs `crates/mosh`'s [`Transport`] on a
//! datagram flow — its timers, its flow rebuilds and roaming, the host's
//! frames into the pane's byte channel.
//!
//! One task owns the transport, the flow and the clock: datagrams in, input
//! from the session, and the transport's deadline, whichever comes first;
//! then whatever the transport asks, in order (a datagram out, a frame for
//! the terminal, a fresh flow). A frame's bytes go straight into the
//! stream from here, in the order the transport applied them: no hop.
//!
//! Predictive echo's evidence rides the same channel: after a frame that
//! moves mosh's echo acknowledgement, a mark ([`crate::view_marks::ECHO_ACK`])
//! says how many bytes of the input written into the channel the server has
//! echoed (if it was going to) — the input's own byte offsets, which the view
//! counts as it writes, so it never needs mosh's state numbers. The view
//! judges its guesses by it exactly where the frame landed.
//!
//! The flow is a connected UDP socket ([`SystemUdp`]); behind the
//! [`UdpNetwork`] seam the tests swap in an in-memory network that drops and
//! blackholes on command ([`fake`]). mosh doesn't care which socket a
//! datagram comes from: a rebuild (the transport's liveness check, a forced
//! resume) or a roam (the network changed) opens a fresh one, and the
//! server re-homes to it on the next datagram.

use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use moshpit_mosh::{ChannelState, Diagnostics, Event as MoshEvent, Transport, TransportConfig};
use moshpit_stream::{Mark, Stream};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Opens datagram flows to a server.
pub trait UdpNetwork: Send + Sync {
    fn open(&self, server: SocketAddr) -> BoxFuture<'static, io::Result<Box<dyn UdpFlow>>>;
}

/// One flow: datagrams to and from the server it was opened for.
pub trait UdpFlow: Send + Sync {
    fn send<'a>(&'a self, datagram: &'a [u8]) -> BoxFuture<'a, io::Result<()>>;
    fn recv<'a>(&'a self, buf: &'a mut [u8]) -> BoxFuture<'a, io::Result<usize>>;
}

/// The system's UDP: a socket bound to the wildcard of the server's family,
/// connected to the server (so the kernel picks the route, and an ICMP error
/// comes back as an error on this socket alone).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemUdp;

impl UdpNetwork for SystemUdp {
    fn open(&self, server: SocketAddr) -> BoxFuture<'static, io::Result<Box<dyn UdpFlow>>> {
        Box::pin(async move {
            let local: SocketAddr = if server.is_ipv4() {
                (Ipv4Addr::UNSPECIFIED, 0).into()
            } else {
                (Ipv6Addr::UNSPECIFIED, 0).into()
            };
            let socket = UdpSocket::bind(local).await?;
            socket.connect(server).await?;
            Ok(Box::new(SystemFlow(socket)) as Box<dyn UdpFlow>)
        })
    }
}

struct SystemFlow(UdpSocket);

impl UdpFlow for SystemFlow {
    fn send<'a>(&'a self, datagram: &'a [u8]) -> BoxFuture<'a, io::Result<()>> {
        Box::pin(async move { self.0.send(datagram).await.map(|_| ()) })
    }

    fn recv<'a>(&'a self, buf: &'a mut [u8]) -> BoxFuture<'a, io::Result<usize>> {
        Box::pin(self.0.recv(buf))
    }
}

/// What the session tells the mosh loop.
#[derive(Debug)]
pub enum MoshCommand {
    /// Keystrokes or a paste, in the order typed. `end`: the offset of the
    /// byte after them in everything the view wrote into the channel.
    Keys {
        bytes: Vec<u8>,
        end: u64,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    /// The app came back: `force` after a real suspension (a fresh flow; no
    /// forced repaint, B619), otherwise a datagram now so the server
    /// re-homes.
    Resume {
        force: bool,
    },
    /// The network path changed: a fresh flow on the new path.
    Roam,
    /// The person's Repaint (the mosh diagnostics): mosh-server redraws the
    /// whole screen (`Transport::request_full_redraw`), the field check for
    /// a screen that drifted from the server's (B338).
    Repaint,
    /// The keystroke bytes the server hasn't acked, asked as the leg goes
    /// (B618): what a flow replaced by another server never delivered is
    /// said, never dropped in silence.
    Undelivered(tokio::sync::oneshot::Sender<usize>),
    /// mosh with tmux, a scroll over a pane whose program doesn't want the
    /// mouse (B362): page tmux's history in copy-mode on the client mosh
    /// renders — `prefix` + `[` to enter it (only when not in it), then
    /// PageUp (positive `lines`) or PageDown (negative, only while in it),
    /// at most a page every [`PAGE_EVERY_MS`]. The next keystrokes leave
    /// copy-mode first (`q`, on the same lane), so they reach the shell.
    CopyScroll {
        lines: i64,
        prefix: Vec<u8>,
    },
    /// mosh with tmux, a mouse report for the program in tmux's client (a
    /// scroll's wheel over a pane whose program wants the mouse, B362): out
    /// of the copy-mode a scroll may have left the client in first (`q`, on
    /// the same lane), so the report reaches the program, not copy-mode.
    Mouse(Vec<u8>),
    /// mosh with tmux: whether tmux has the pane on screen in copy-mode, as
    /// the sidecar read it (B614). The copy-mode latch follows it.
    CopyModeIs(bool),
    /// Answer once mosh-server has acknowledged every user state queued so
    /// far (it acknowledges a state once it has written its keystrokes into
    /// the terminal): a keystroke sent before is in the tty. Answered at
    /// once when nothing is outstanding; dropped unanswered when the loop
    /// ends. Bounding the wait is the asker's.
    Barrier(tokio::sync::oneshot::Sender<()>),
    /// Stop: no more datagrams.
    Close,
}

/// The fastest a scroll pages tmux's copy-mode (a page a tick would rip
/// through the history on a fling).
pub const PAGE_EVERY_MS: u64 = 180;

/// How long the latch, moved ahead of tmux by our own keys, disbelieves a
/// report that says otherwise: what tmux said before our keys reached it
/// (they go over mosh, its reports over the sidecar's SSH).
pub const COPY_MODE_SETTLE_MS: u64 = 1000;

/// Whether tmux's client (the one mosh renders) is in copy-mode, and when a
/// scroll last paged (B362). A latch our scrolls and keys move at once,
/// kept to tmux's own `#{pane_in_mode}` of the pane on screen (B614: as a
/// latch alone it put a `q` in front of the person's own `q` — the second
/// one landed in the shell, Claude, vim — and in front of the first key in
/// another pane, and never learned of a pane left in copy-mode).
#[derive(Debug, Default)]
pub(crate) struct CopyMode {
    on: bool,
    last_page_at: Option<u64>,
    /// When our own keys last moved `on`, until tmux agrees.
    moved_at: Option<u64>,
    /// What tmux last said.
    reported: Option<bool>,
}

impl CopyMode {
    /// The keys for one scroll step, or nothing (a step down while not in
    /// copy-mode, or too soon after the last page).
    pub(crate) fn page(&mut self, lines: i64, prefix: &[u8], now: u64) -> Option<Vec<u8>> {
        self.settle(now);
        if lines == 0
            || self
                .last_page_at
                .is_some_and(|at| now.saturating_sub(at) < PAGE_EVERY_MS)
        {
            return None;
        }
        let keys = if lines > 0 {
            let mut keys = Vec::new();
            if !self.on {
                keys.extend_from_slice(prefix);
                keys.push(b'[');
                self.moved(true, now);
            }
            keys.extend_from_slice(b"\x1b[5~");
            keys
        } else if self.on {
            b"\x1b[6~".to_vec()
        } else {
            return None;
        };
        self.last_page_at = Some(now);
        Some(keys)
    }

    /// Keystrokes while in copy-mode: `q` leaves it first, once. The
    /// person's own `q` — or Esc — is that `q` (B614: it used to go out
    /// as `qq`, or `q` then an Esc the shell read as Meta).
    pub(crate) fn leave(&mut self, keys: &mut Vec<u8>, now: u64) {
        self.settle(now);
        if !self.on {
            return;
        }
        self.moved(false, now);
        if keys.as_slice() == b"q" || keys.as_slice() == b"\x1b" {
            *keys = b"q".to_vec();
        } else {
            keys.insert(0, b'q');
        }
    }

    /// tmux's word on the pane on screen (`#{pane_in_mode}`, read by the
    /// sidecar on every `%pane-mode-changed` and pane switch). Taken at
    /// once, unless our own keys moved the latch the other way within
    /// [`COPY_MODE_SETTLE_MS`]: then it is kept for when that has passed.
    pub(crate) fn observe(&mut self, in_mode: bool, now: u64) {
        self.reported = Some(in_mode);
        if in_mode == self.on {
            self.moved_at = None;
            return;
        }
        if self
            .moved_at
            .is_some_and(|at| now.saturating_sub(at) < COPY_MODE_SETTLE_MS)
        {
            return;
        }
        self.on = in_mode;
        self.moved_at = None;
    }

    fn moved(&mut self, on: bool, now: u64) {
        self.on = on;
        self.moved_at = Some(now);
    }

    /// Once our own move has had its time, tmux's last word stands.
    fn settle(&mut self, now: u64) {
        if self
            .moved_at
            .is_some_and(|at| now.saturating_sub(at) >= COPY_MODE_SETTLE_MS)
        {
            self.moved_at = None;
            if let Some(reported) = self.reported {
                self.on = reported;
            }
        }
    }
}

/// Ordered terminal emission from `mosh_udp`: optional resize release mark,
/// lossless host bytes in transport order, and optional echo ack mark.
#[derive(Debug, Default, PartialEq, Eq)]
struct MoshOutputChunk {
    apply_deferred_resize: bool,
    bytes: Vec<u8>,
    echo_ack: Option<u64>,
}

impl MoshOutputChunk {
    fn is_empty(&self) -> bool {
        !self.apply_deferred_resize && self.bytes.is_empty() && self.echo_ack.is_none()
    }
}

#[derive(Debug)]
struct PendingMoshResize {
    cols: u16,
    rows: u16,
    prev_rows: u16,
    width_changed: bool,
    was_bottom_anchored: bool,
    latest_bottom_row: Option<u16>,
    matched: bool,
    matched_at: Option<u64>,
    settle_until: u64,
    buffered: Vec<u8>,
    echo_ack: Option<u64>,
}

/// Coalesces mosh's pre-SIGWINCH full-screen redraw with the remote program's
/// post-SIGWINCH redraw without dropping or reordering any diff bytes.
#[derive(Debug)]
struct ResizeCoalescer {
    last_grid: (u16, u16),
    last_bottom_row: Option<u16>,
    has_painted: bool,
    pending: Option<PendingMoshResize>,
}

impl ResizeCoalescer {
    fn new(grid: (u16, u16)) -> Self {
        Self {
            last_grid: grid,
            last_bottom_row: None,
            has_painted: false,
            pending: None,
        }
    }

    fn request_resize(&mut self, cols: u16, rows: u16, now: u64) -> Option<MoshOutputChunk> {
        if !self.has_painted || self.last_grid == (cols, rows) {
            self.last_grid = (cols, rows);
            let mut chunk = self.flush().unwrap_or_default();
            chunk.apply_deferred_resize = true;
            return Some(chunk);
        }
        let flushed = self.flush();
        let (prev_cols, prev_rows) = self.last_grid;
        let width_changed = cols != prev_cols;
        let was_bottom_anchored = self
            .last_bottom_row
            .is_some_and(|b| b.saturating_add(2) >= prev_rows);
        self.last_grid = (cols, rows);
        self.pending = Some(PendingMoshResize {
            cols,
            rows,
            prev_rows,
            width_changed,
            was_bottom_anchored,
            latest_bottom_row: None,
            matched: false,
            matched_at: None,
            settle_until: now.saturating_add(if width_changed { 900 } else { 700 }),
            buffered: Vec::new(),
            echo_ack: None,
        });
        flushed
    }

    fn on_host_frame(
        &mut self,
        shown_size: (u16, u16),
        bottom_row: Option<u16>,
        bytes: Vec<u8>,
        echo_ack: Option<u64>,
        now: u64,
    ) -> Option<MoshOutputChunk> {
        if !bytes.is_empty() {
            self.has_painted = true;
        }
        let Some(pr) = self.pending.as_mut() else {
            if shown_size == self.last_grid && bottom_row.is_some() {
                self.last_bottom_row = bottom_row;
            }
            let chunk = MoshOutputChunk {
                apply_deferred_resize: false,
                bytes,
                echo_ack,
            };
            return (!chunk.is_empty()).then_some(chunk);
        };
        if !pr.matched && shown_size != (pr.cols, pr.rows) {
            if bottom_row.is_some() {
                self.last_bottom_row = bottom_row;
            }
            // In-flight old-size diff: pass through directly so local pre-resize
            // buffer and mosh diff state stay synchronized.
            let chunk = MoshOutputChunk {
                apply_deferred_resize: false,
                bytes,
                echo_ack,
            };
            return (!chunk.is_empty()).then_some(chunk);
        }
        pr.latest_bottom_row = bottom_row;
        let min_gap = (pr.rows / 3).max(4);
        let collapsed_clear =
            pr.was_bottom_anchored && pr.rows >= 6 && bottom_row.is_none_or(|b| b <= 1);
        let missing_bottom_third = pr.was_bottom_anchored
            && pr.rows >= 12
            && bottom_row.is_none_or(|b| b.saturating_add(min_gap) < pr.rows);
        let incomplete = bottom_row.is_none()
            || collapsed_clear
            || missing_bottom_third
            || (pr.was_bottom_anchored
                && pr.rows > pr.prev_rows
                && bottom_row.is_some_and(|b| b < pr.prev_rows));
        if !pr.matched {
            pr.matched = true;
            pr.matched_at = Some(now);
            pr.buffered.extend_from_slice(&bytes);
            pr.settle_until = now.saturating_add(if incomplete { 350 } else { 130 });
        } else if !bytes.is_empty() {
            pr.buffered.extend_from_slice(&bytes);
            let matched_at = pr.matched_at.unwrap_or(now);
            let extend = if incomplete { 200 } else { 60 };
            let max_cap = if pr.width_changed { 800 } else { 600 };
            pr.settle_until = now
                .saturating_add(extend)
                .min(matched_at.saturating_add(max_cap));
        }
        if let Some(ack) = echo_ack {
            pr.echo_ack = Some(ack);
        }
        if pr.settle_until <= now {
            return self.flush();
        }
        None
    }

    fn next_deadline(&self) -> Option<u64> {
        self.pending.as_ref().map(|pr| pr.settle_until)
    }

    fn flush_if_due(&mut self, now: u64) -> Option<MoshOutputChunk> {
        if self
            .pending
            .as_ref()
            .is_some_and(|pr| pr.settle_until <= now)
        {
            self.flush()
        } else {
            None
        }
    }

    fn flush(&mut self) -> Option<MoshOutputChunk> {
        let pr = self.pending.take()?;
        if let Some(bottom) = pr.latest_bottom_row {
            self.last_bottom_row = Some(bottom);
        }
        Some(MoshOutputChunk {
            apply_deferred_resize: true,
            bytes: pr.buffered,
            echo_ack: pr.echo_ack,
        })
    }
}

fn emit_mosh_chunk(chunk: MoshOutputChunk, output: &Arc<Stream>, painted: &Option<Painted>) {
    if chunk.is_empty() {
        return;
    }
    if chunk.apply_deferred_resize {
        output.mark(Mark {
            code: crate::tmux_leg::mark::APPLY_DEFERRED_RESIZE,
            arg: 0,
        });
    }
    if !chunk.bytes.is_empty() {
        output.push(&chunk.bytes);
        if let Some(painted) = painted {
            painted.stamp.store((painted.clock)(), Ordering::Relaxed);
        }
    }
    if let Some(covered) = chunk.echo_ack {
        output.mark(Mark {
            code: crate::tmux_leg::mark::ECHO_ACK,
            arg: i64::try_from(covered).unwrap_or(i64::MAX),
        });
    }
}

/// What the mosh loop tells the session.
#[derive(Debug, Clone, PartialEq)]
pub enum MoshNote {
    /// The first datagram from the server arrived: from here on the server
    /// is never killed for having been unreachable.
    FirstContact,
    /// Nothing comes back: offer SSH. `first_contact`: whether anything ever
    /// did (if not, the server is waiting for a client that won't come, and
    /// is reaped).
    ReturnPathDead {
        first_contact: bool,
    },
    /// A datagram from the server, after a [`MoshNote::ReturnPathDead`]: the
    /// path heals (B400). The next outage is reported again.
    ReturnPathAlive,
    /// While the return path is reported dead, whether keystrokes wait for
    /// mosh-server's ack (kept until it comes, B618): the banner says they
    /// go once the connection is back (B854). Said as it changes.
    TypedWaits(bool),
    /// mosh-server ended the session; the transport acked it and closed.
    SessionEnded,
    /// mosh-server is gone: after first contact its port refuses
    /// ([`Refusals`]) and nothing comes back (the host rebooted, the server
    /// was killed, or timed out while the phone was away). The loop stops;
    /// the session dials again (B402). It used to go on sending into the
    /// closed port: a frozen screen behind a live pill, then the banner
    /// offering SSH on a network that was fine.
    ServerGone,
    Metrics {
        srtt_ms: f64,
        roaming: bool,
    },
    /// The protocol's counters (the pill's long-press popover), at most
    /// every [`DIAGNOSTICS_INTERVAL`] while they move.
    Diagnostics(Diagnostics),
    /// The loop is over (closed, or after the session ended).
    Finished,
}

/// A running mosh loop.
pub struct MoshLoop {
    pub commands: mpsc::UnboundedSender<MoshCommand>,
    pub task: JoinHandle<()>,
}

/// What a mosh loop starts from.
pub struct MoshStart {
    pub server: SocketAddr,
    pub key: [u8; 16],
    pub config: TransportConfig,
    pub grid: (u16, u16),
    /// Stamped with `clock()` whenever a frame brings bytes for the screen:
    /// the switch veil of mosh + herdr lifts once a repaint is over.
    pub painted: Option<Painted>,
}

/// Where the loop says when the screen last got bytes, on the session's
/// clock.
pub struct Painted {
    pub stamp: Arc<AtomicU64>,
    pub clock: Box<dyn Fn() -> u64 + Send + Sync>,
}

/// Starts the loop on the current runtime. `output` gets the host's bytes,
/// `notes` what the session needs to hear.
pub fn spawn(
    net: Arc<dyn UdpNetwork>,
    start: MoshStart,
    output: Arc<Stream>,
    notes: Box<dyn Fn(MoshNote) + Send + Sync>,
) -> MoshLoop {
    let (commands, rx) = mpsc::unbounded_channel();
    let task = tokio::spawn(run(net, start, output, rx, notes));
    MoshLoop { commands, task }
}

/// The transport's clock: milliseconds since the loop began, plus a second
/// (the transport's timers never see 0).
#[derive(Clone, Copy)]
struct Clock {
    epoch: Instant,
}

const CLOCK_OFFSET_MS: u64 = 1_000;

impl Clock {
    fn now(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64 + CLOCK_OFFSET_MS
    }

    fn instant(&self, ms: u64) -> Instant {
        self.epoch + Duration::from_millis(ms.saturating_sub(CLOCK_OFFSET_MS))
    }
}

/// How often the RTT goes up to the UI at most (it moves with every
/// datagram); a roaming change goes at once.
const METRICS_INTERVAL: Duration = Duration::from_secs(1);

/// How often the protocol's counters go up to the UI at most while they
/// move (the Swift transport published on every datagram).
pub const DIAGNOSTICS_INTERVAL: Duration = Duration::from_millis(500);

enum Woke {
    Datagram(usize),
    RecvFailed(io::Error),
    Command(Option<MoshCommand>),
    Timer,
}

async fn recv_on(flow: &Option<Box<dyn UdpFlow>>, buf: &mut [u8]) -> io::Result<usize> {
    match flow {
        Some(flow) => flow.recv(buf).await,
        None => std::future::pending().await,
    }
}

/// An error that is not this flow's death (B613): an ICMP message about an
/// earlier datagram (the server's port closed for a moment, a router's
/// complaint: host or network unreachable), a full interface queue
/// (`ENOBUFS`, a paste's burst), an interrupted or would-block call. The
/// socket stays and mosh's retransmission carries the state; dropping it
/// left the client deaf for a second, the burst's acks unread, and a big
/// paste failed at the same point every time until its keystrokes aged
/// out. Only a socket that can't send at all (its address gone, the
/// interface down) takes a fresh flow.
fn is_transient(error: &io::Error) -> bool {
    is_refusal(error)
        || matches!(
            error.kind(),
            io::ErrorKind::Interrupted
                | io::ErrorKind::WouldBlock
                | io::ErrorKind::HostUnreachable
                | io::ErrorKind::NetworkUnreachable
        )
        || error
            .raw_os_error()
            .is_some_and(|code| Some(code) == ENOBUFS)
}

/// `ENOBUFS`: the output queue is full. std names no kind for it.
#[cfg(target_vendor = "apple")]
const ENOBUFS: Option<i32> = Some(55);
#[cfg(any(target_os = "linux", target_os = "android"))]
const ENOBUFS: Option<i32> = Some(105);
#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
const ENOBUFS: Option<i32> = None;

/// The server's port refused an earlier datagram (ICMP port unreachable:
/// nothing listens there; `ConnectionReset` where the system words it so).
fn is_refusal(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::ConnectionRefused | io::ErrorKind::ConnectionReset
    )
}

/// Refusals that make the server gone, at least this many…
pub const GONE_REFUSALS: u32 = 3;
/// …spanning at least this long, with nothing heard from the server since
/// the first.
pub const GONE_AFTER_MS: u64 = 3_000;

/// The server's port refusing, since the server was last heard (B402).
/// Counted only after first contact: a port that refuses from the start is
/// a firewall rejecting mosh's UDP, where dialing again would only loop —
/// the return-path banner's offer of SSH is the answer there. A refusal or
/// two is a moment's complaint; refusals for seconds on end, with nothing
/// back, are a server no longer there.
#[derive(Debug, Default)]
pub(crate) struct Refusals {
    first_at: Option<u64>,
    count: u32,
}

impl Refusals {
    /// A refusal at `now`: whether the server is gone.
    pub(crate) fn refused(&mut self, now: u64) -> bool {
        let first = *self.first_at.get_or_insert(now);
        self.count = self.count.saturating_add(1);
        self.count >= GONE_REFUSALS && now.saturating_sub(first) >= GONE_AFTER_MS
    }

    /// A datagram came from the server.
    pub(crate) fn heard(&mut self) {
        *self = Self::default();
    }
}

async fn run(
    net: Arc<dyn UdpNetwork>,
    start: MoshStart,
    output: Arc<Stream>,
    mut commands: mpsc::UnboundedReceiver<MoshCommand>,
    notes: Box<dyn Fn(MoshNote) + Send + Sync>,
) {
    let clock = Clock {
        epoch: Instant::now(),
    };
    let mut transport = match Transport::new(&start.key, start.config) {
        Ok(transport) => transport,
        Err(error) => {
            log::error!("mosh: the session key is unusable: {error:?}");
            notes(MoshNote::Finished);
            return;
        }
    };
    let mut flow: Option<Box<dyn UdpFlow>> = None;
    let (cols, rows) = start.grid;
    transport.start(i32::from(cols), i32::from(rows), clock.now());
    open_flow(&net, start.server, &mut flow, &mut transport, clock).await;

    let mut buf = vec![0u8; 65_536];
    let mut echo = EchoOffsets::default();
    let mut coalescer = ResizeCoalescer::new(start.grid);
    let mut first_contact = false;
    let mut commands_open = true;
    let mut metrics_sent: Option<(Instant, bool)> = None;
    let mut diagnostics_sent: Option<(Instant, Diagnostics)> = None;
    // Barriers waiting for the server's acknowledgement: (the newest user
    // state carrying input when asked, who waits).
    let mut barriers: Vec<(u64, tokio::sync::oneshot::Sender<()>)> = Vec::new();
    let mut finished = false;
    let mut copy = CopyMode::default();
    let mut refusals = Refusals::default();
    let mut gone = false;
    // A ReturnPathDead said, and nothing heard since.
    let mut path_reported = false;
    // TypedWaits as last said.
    let mut typed_waits = false;
    loop {
        while let Some(event) = transport.poll_event() {
            match event {
                MoshEvent::Transmit(datagram) => {
                    if let Some(current) = &flow
                        && let Err(error) = current.send(&datagram).await
                    {
                        if is_refusal(&error) {
                            gone |= first_contact && refusals.refused(clock.now());
                        } else if !is_transient(&error) {
                            log::info!("mosh: send failed ({error}); a fresh flow follows");
                            flow = None;
                            transport.on_channel_state(ChannelState::Failed, clock.now());
                        }
                    }
                }
                MoshEvent::HostFrame(frame) => {
                    let echo_ack = echo.acked(frame.echo_ack);
                    let shown_size = transport.shown_size();
                    let bottom_row = transport.shown_bottom_non_blank_row();
                    if let Some(chunk) = coalescer.on_host_frame(
                        shown_size,
                        bottom_row,
                        frame.bytes,
                        echo_ack,
                        clock.now(),
                    ) {
                        emit_mosh_chunk(chunk, &output, &start.painted);
                    }
                }
                MoshEvent::RebuildFlow | MoshEvent::RestartFlow => {
                    open_flow(&net, start.server, &mut flow, &mut transport, clock).await;
                }
                MoshEvent::ReturnPathDead => {
                    path_reported = true;
                    notes(MoshNote::ReturnPathDead { first_contact });
                }
                MoshEvent::SessionEnded => notes(MoshNote::SessionEnded),
                MoshEvent::Metrics { srtt_ms, roaming } => {
                    let due = match metrics_sent {
                        None => true,
                        Some((at, was_roaming)) => {
                            was_roaming != roaming || at.elapsed() >= METRICS_INTERVAL
                        }
                    };
                    if due {
                        metrics_sent = Some((Instant::now(), roaming));
                        notes(MoshNote::Metrics { srtt_ms, roaming });
                    }
                }
                MoshEvent::Acked(acked) => {
                    for (_, reply) in barriers.extract_if(.., |(wanted, _)| *wanted <= acked) {
                        let _ = reply.send(());
                    }
                }
                MoshEvent::Finished => finished = true,
            }
        }
        let diagnostics = transport.diagnostics();
        if !first_contact && diagnostics.datagrams_received > 0 {
            first_contact = true;
            notes(MoshNote::FirstContact);
        }
        let due = match &diagnostics_sent {
            None => true,
            Some((at, sent)) => *sent != diagnostics && at.elapsed() >= DIAGNOSTICS_INTERVAL,
        };
        if due {
            diagnostics_sent = Some((Instant::now(), diagnostics.clone()));
            notes(MoshNote::Diagnostics(diagnostics));
        }
        let waits = path_reported && transport.undelivered_keystroke_bytes() > 0;
        if waits != typed_waits {
            typed_waits = waits;
            notes(MoshNote::TypedWaits(waits));
        }
        if let Some(chunk) = coalescer.flush_if_due(clock.now()) {
            emit_mosh_chunk(chunk, &output, &start.painted);
        }
        if finished {
            if let Some(chunk) = coalescer.flush() {
                emit_mosh_chunk(chunk, &output, &start.painted);
            }
            break;
        }
        if gone {
            log::info!("mosh: the server's port keeps refusing; mosh-server is gone");
            if let Some(chunk) = coalescer.flush() {
                emit_mosh_chunk(chunk, &output, &start.painted);
            }
            notes(MoshNote::ServerGone);
            break;
        }
        let deadline = [transport.next_deadline(), coalescer.next_deadline()]
            .into_iter()
            .flatten()
            .min()
            .map(|ms| clock.instant(ms));
        let woke = tokio::select! {
            received = recv_on(&flow, &mut buf) => match received {
                Ok(len) => Woke::Datagram(len),
                Err(error) => Woke::RecvFailed(error),
            },
            command = commands.recv(), if commands_open => Woke::Command(command),
            () = sleep_until(deadline) => Woke::Timer,
        };
        let now = clock.now();
        match woke {
            Woke::Datagram(len) => {
                refusals.heard();
                transport.receive(&buf[..len], now);
                // The transport counts anything that lands as the path
                // alive, even a datagram that doesn't decrypt.
                if std::mem::take(&mut path_reported) {
                    notes(MoshNote::ReturnPathAlive);
                }
            }
            Woke::RecvFailed(error) => {
                if is_refusal(&error) {
                    gone |= first_contact && refusals.refused(now);
                } else if !is_transient(&error) {
                    log::info!("mosh: receive failed ({error}); a fresh flow follows");
                    flow = None;
                    transport.on_channel_state(ChannelState::Failed, now);
                }
            }
            Woke::Command(Some(command)) => match command {
                MoshCommand::Keys { mut bytes, end } => {
                    // Out of the copy-mode a scroll put tmux's client in,
                    // on the same lane, so the keys reach the shell (B362).
                    copy.leave(&mut bytes, now);
                    match transport.send(&bytes, now) {
                        Some(num) => echo.sent(num, end),
                        // Nothing queued, nothing to echo.
                        None => echo.skip(end),
                    }
                }
                MoshCommand::CopyScroll { lines, prefix } => {
                    // Not the view's bytes: nothing of `end` to echo.
                    if let Some(keys) = copy.page(lines, &prefix, now) {
                        let _ = transport.send(&keys, now);
                    }
                }
                MoshCommand::Mouse(mut bytes) => {
                    // Neither the view's bytes.
                    if !bytes.is_empty() {
                        copy.leave(&mut bytes, now);
                        let _ = transport.send(&bytes, now);
                    }
                }
                MoshCommand::CopyModeIs(in_mode) => copy.observe(in_mode, now),
                MoshCommand::Resize { cols, rows } => {
                    transport.resize(i32::from(cols), i32::from(rows), now);
                    if let Some(chunk) = coalescer.request_resize(cols, rows, now) {
                        emit_mosh_chunk(chunk, &output, &start.painted);
                    }
                }
                // A long absence's return: a fresh flow, no forced repaint
                // (B619).
                MoshCommand::Resume { force: true } => transport.replace_flow(now),
                MoshCommand::Resume { force: false } => transport.resume(false, now),
                MoshCommand::Barrier(reply) => {
                    // The newest input, not an idle state after it: the
                    // server acks one of those only when it next speaks
                    // (B522).
                    let wanted = transport.newest_input_num();
                    if transport.is_delivered(wanted) {
                        let _ = reply.send(());
                    } else {
                        barriers.push((wanted, reply));
                    }
                }
                MoshCommand::Roam => {
                    open_flow(&net, start.server, &mut flow, &mut transport, clock).await;
                    transport.on_better_path(true, clock.now());
                }
                MoshCommand::Repaint => transport.request_full_redraw(now),
                MoshCommand::Undelivered(reply) => {
                    let _ = reply.send(transport.undelivered_keystroke_bytes());
                }
                MoshCommand::Close => transport.close(),
            },
            Woke::Command(None) => {
                commands_open = false;
                transport.close();
            }
            Woke::Timer => {
                transport.on_timer(now);
                if let Some(chunk) = coalescer.flush_if_due(now) {
                    emit_mosh_chunk(chunk, &output, &start.painted);
                }
            }
        }
    }
    notes(MoshNote::Finished);
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// mosh's user state numbers → the input's byte offsets: which state
/// carried the input up to which offset, so an echo ack (a state number)
/// becomes "the input up to here" for the view.
#[derive(Debug, Default)]
pub(crate) struct EchoOffsets {
    /// (state number, offset after its input), oldest first.
    sent: std::collections::VecDeque<(u64, u64)>,
    /// Input that never became a state (nothing to wait for), up to here.
    skipped: u64,
    /// The offset last told.
    told: u64,
}

impl EchoOffsets {
    pub fn sent(&mut self, num: u64, end: u64) {
        self.sent.push_back((num, end));
    }

    pub fn skip(&mut self, end: u64) {
        self.skipped = self.skipped.max(end);
    }

    /// The echo ack `ack` came: the offset it covers, if it moved.
    pub fn acked(&mut self, ack: u64) -> Option<u64> {
        let mut covered = self.told.max(self.skipped);
        while let Some(&(num, end)) = self.sent.front() {
            if num > ack {
                break;
            }
            covered = covered.max(end);
            self.sent.pop_front();
        }
        if covered > self.told {
            self.told = covered;
            Some(covered)
        } else {
            None
        }
    }
}

/// A fresh flow in place of the current one; the transport hears it is
/// ready (it nudges a datagram out) or failed (it tries again in a second).
async fn open_flow(
    net: &Arc<dyn UdpNetwork>,
    server: SocketAddr,
    flow: &mut Option<Box<dyn UdpFlow>>,
    transport: &mut Transport,
    clock: Clock,
) {
    *flow = None;
    match net.open(server).await {
        Ok(fresh) => {
            *flow = Some(fresh);
            transport.on_channel_state(ChannelState::Ready, clock.now());
        }
        Err(error) => {
            log::info!("mosh: no flow to {server} ({error})");
            transport.on_channel_state(ChannelState::Failed, clock.now());
        }
    }
}

/// An in-memory network for tests: flows that reach a [`fake::Server`]
/// end, with switches to drop either direction.
#[doc(hidden)]
pub mod fake {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct State {
        next_flow: u64,
        /// Server → client queues, by flow.
        flows: HashMap<u64, mpsc::UnboundedSender<Down>>,
        drop_up: bool,
        drop_down: bool,
        /// Nothing listens on the server's port: each datagram sent comes
        /// back as a refusal on its flow (ICMP port unreachable).
        refuse: bool,
        /// The flow the server last heard from (where its replies go, as a
        /// mosh-server replies to the client's latest address).
        latest: Option<u64>,
        opened: u64,
        sent_up: u64,
        /// Every `n`-th send fails with this error, nothing sent (B613).
        fail_sends: Option<(u64, Arc<dyn Fn() -> io::Error + Send + Sync>)>,
    }

    /// What a flow's receive gets.
    enum Down {
        Datagram(Vec<u8>),
        Refused,
    }

    /// The network: opens flows, holds the switches.
    #[derive(Clone)]
    pub struct Net {
        state: Arc<Mutex<State>>,
        up: mpsc::UnboundedSender<Vec<u8>>,
    }

    /// The server's end of the network.
    pub struct Server {
        state: Arc<Mutex<State>>,
        up: mpsc::UnboundedReceiver<Vec<u8>>,
    }

    pub fn network() -> (Net, Server) {
        let state = Arc::new(Mutex::new(State::default()));
        let (up, rx) = mpsc::unbounded_channel();
        (
            Net {
                state: state.clone(),
                up,
            },
            Server { state, up: rx },
        )
    }

    impl Net {
        /// Drop everything the client sends.
        pub fn drop_up(&self, drop: bool) {
            self.state.lock().unwrap().drop_up = drop;
        }

        /// Drop everything the server sends (a dead return path).
        pub fn drop_down(&self, drop: bool) {
            self.state.lock().unwrap().drop_down = drop;
        }

        /// The server's port closes (mosh-server gone): every datagram the
        /// client sends is refused.
        pub fn refuse(&self, refuse: bool) {
            self.state.lock().unwrap().refuse = refuse;
        }

        /// Every `every`-th datagram the client sends fails with
        /// `error()` instead (a full interface queue, a router's
        /// complaint); `None` stops it.
        pub fn fail_sends(&self, fail: Option<(u64, Arc<dyn Fn() -> io::Error + Send + Sync>)>) {
            self.state.lock().unwrap().fail_sends = fail;
        }

        /// Flows opened so far.
        pub fn opened(&self) -> u64 {
            self.state.lock().unwrap().opened
        }

        /// Datagrams the client sent (dropped or not).
        pub fn sent_up(&self) -> u64 {
            self.state.lock().unwrap().sent_up
        }
    }

    impl UdpNetwork for Net {
        fn open(&self, _server: SocketAddr) -> BoxFuture<'static, io::Result<Box<dyn UdpFlow>>> {
            let (tx, rx) = mpsc::unbounded_channel();
            let id = {
                let mut state = self.state.lock().unwrap();
                state.next_flow += 1;
                state.opened += 1;
                let id = state.next_flow;
                state.flows.insert(id, tx);
                id
            };
            let flow = Flow {
                id,
                state: self.state.clone(),
                up: self.up.clone(),
                down: tokio::sync::Mutex::new(rx),
            };
            Box::pin(async move { Ok(Box::new(flow) as Box<dyn UdpFlow>) })
        }
    }

    struct Flow {
        id: u64,
        state: Arc<Mutex<State>>,
        up: mpsc::UnboundedSender<Vec<u8>>,
        down: tokio::sync::Mutex<mpsc::UnboundedReceiver<Down>>,
    }

    impl Drop for Flow {
        fn drop(&mut self) {
            self.state.lock().unwrap().flows.remove(&self.id);
        }
    }

    impl UdpFlow for Flow {
        fn send<'a>(&'a self, datagram: &'a [u8]) -> BoxFuture<'a, io::Result<()>> {
            Box::pin(async move {
                let deliver = {
                    let mut state = self.state.lock().unwrap();
                    state.sent_up += 1;
                    if let Some((every, error)) = &state.fail_sends
                        && state.sent_up.is_multiple_of(*every)
                    {
                        return Err(error());
                    }
                    if state.refuse {
                        if let Some(own) = state.flows.get(&self.id) {
                            let _ = own.send(Down::Refused);
                        }
                        false
                    } else if state.drop_up {
                        false
                    } else {
                        state.latest = Some(self.id);
                        true
                    }
                };
                if deliver {
                    let _ = self.up.send(datagram.to_vec());
                }
                Ok(())
            })
        }

        fn recv<'a>(&'a self, buf: &'a mut [u8]) -> BoxFuture<'a, io::Result<usize>> {
            Box::pin(async move {
                let mut down = self.down.lock().await;
                match down.recv().await {
                    Some(Down::Datagram(datagram)) => {
                        let len = datagram.len().min(buf.len());
                        buf[..len].copy_from_slice(&datagram[..len]);
                        Ok(len)
                    }
                    Some(Down::Refused) => Err(io::ErrorKind::ConnectionRefused.into()),
                    None => std::future::pending().await,
                }
            })
        }
    }

    impl Server {
        /// The next datagram the client sent (and the network let through).
        pub async fn recv(&mut self) -> Option<Vec<u8>> {
            self.up.recv().await
        }

        /// A datagram the client sent, if one is waiting.
        pub fn try_recv(&mut self) -> Option<Vec<u8>> {
            self.up.try_recv().ok()
        }

        /// Sends to the client's latest flow, unless the return path drops it.
        pub fn send(&self, datagram: Vec<u8>) {
            let state = self.state.lock().unwrap();
            if state.drop_down {
                return;
            }
            if let Some(tx) = state.latest.and_then(|id| state.flows.get(&id)) {
                let _ = tx.send(Down::Datagram(datagram));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use moshpit_mosh::Session;
    use moshpit_mosh::harness::{client_instruction, server_datagram};
    use moshpit_mosh::transport::SHUTDOWN_STATE;
    use moshpit_mosh::wire::{
        HostInstruction, UserEvent, decode_user_message, encode_host_message,
    };

    use super::*;

    const KEY: [u8; 16] = *b"0123456789abcdef";

    /// A mosh-server on the fake network that echoes every keystroke: the
    /// user stream applied by state number (a diff counts only from a state
    /// it holds), the host stream diffed from whatever the client acked.
    struct EchoServer {
        session: Session,
        end: fake::Server,
        seq: u64,
        /// The keystrokes of each user state it holds.
        user: BTreeMap<u64, Vec<u8>>,
        newest_user: u64,
        echoed: usize,
        /// Everything it printed, and how much of it each host state holds.
        printed: Vec<u8>,
        host: BTreeMap<u64, usize>,
        host_num: u64,
        client_acked_host: u64,
        echo: bool,
        /// Every resize the client sent, in order.
        resizes: Arc<std::sync::Mutex<Vec<(i32, i32)>>>,
    }

    impl EchoServer {
        fn new(end: fake::Server) -> Self {
            Self {
                session: Session::new(&KEY).unwrap(),
                end,
                seq: 0,
                user: BTreeMap::from([(0, Vec::new())]),
                newest_user: 0,
                echoed: 0,
                printed: Vec::new(),
                host: BTreeMap::from([(0, 0)]),
                host_num: 0,
                client_acked_host: 0,
                echo: true,
                resizes: Arc::default(),
            }
        }

        /// Serves until the network goes quiet for good (the test ends).
        async fn serve(mut self) {
            while let Some(datagram) = self.end.recv().await {
                self.take(&datagram);
            }
        }

        fn take(&mut self, datagram: &[u8]) {
            let instruction = client_instruction(&self.session, datagram);
            self.client_acked_host = self.client_acked_host.max(instruction.ack_num);
            if let Some(base) = self.user.get(&instruction.old_num).cloned()
                && instruction.new_num > self.newest_user
            {
                let mut keys = base;
                for event in decode_user_message(&instruction.diff).unwrap() {
                    match event {
                        UserEvent::Keystroke(bytes) => keys.extend_from_slice(&bytes),
                        UserEvent::Resize { width, height } => {
                            self.resizes.lock().unwrap().push((width, height));
                        }
                    }
                }
                self.user.insert(instruction.new_num, keys.clone());
                self.newest_user = instruction.new_num;
                if self.echo && keys.len() > self.echoed {
                    let fresh = keys[self.echoed..].to_vec();
                    self.echoed = keys.len();
                    self.print(&fresh);
                    return;
                }
            }
            self.reply();
        }

        fn print(&mut self, bytes: &[u8]) {
            self.printed.extend_from_slice(bytes);
            self.host_num += 1;
            self.host.insert(self.host_num, self.printed.len());
            self.reply();
        }

        /// The current host state, diffed from the client's acked one, with
        /// the echo ack (every user state it holds has been echoed).
        fn reply(&mut self) {
            let from = self.host.get(&self.client_acked_host).copied().unwrap_or(0);
            let diff = if self.printed.len() > from {
                encode_host_message(&[
                    HostInstruction::HostBytes(self.printed[from..].to_vec()),
                    HostInstruction::EchoAck(self.newest_user),
                ])
            } else {
                Vec::new()
            };
            let datagram = server_datagram(
                &self.session,
                self.seq,
                self.seq,
                self.client_acked_host,
                self.host_num,
                self.newest_user,
                &diff,
                u16::MAX,
            );
            self.seq += 1;
            self.end.send(datagram);
        }

        /// mosh-server's goodbye: the shutdown state.
        fn shut_down(&mut self) {
            let datagram = server_datagram(
                &self.session,
                self.seq,
                self.seq,
                self.host_num,
                SHUTDOWN_STATE,
                self.newest_user,
                &[],
                u16::MAX,
            );
            self.seq += 1;
            self.end.send(datagram);
        }
    }

    fn server_addr() -> SocketAddr {
        "192.0.2.7:60001".parse().unwrap()
    }

    struct Bench {
        net: fake::Net,
        stream: Arc<Stream>,
        notes: mpsc::UnboundedReceiver<(Duration, MoshNote)>,
        mosh: MoshLoop,
        started: Instant,
    }

    fn start(net: fake::Net) -> Bench {
        let (stream, _input) = moshpit_stream::open();
        let stream = Arc::new(stream);
        let (tx, notes) = mpsc::unbounded_channel();
        let started = Instant::now();
        let mosh = spawn(
            Arc::new(net.clone()),
            MoshStart {
                server: server_addr(),
                key: KEY,
                config: crate::Timing::default().mosh,
                grid: (80, 24),
                painted: None,
            },
            stream.clone(),
            Box::new(move |note| {
                let _ = tx.send((started.elapsed(), note));
            }),
        );
        Bench {
            net,
            stream,
            notes,
            mosh,
            started,
        }
    }

    impl Bench {
        /// Waits (virtual time) for a note matching `want`.
        async fn until(&mut self, want: impl Fn(&MoshNote) -> bool) -> (Duration, MoshNote) {
            loop {
                let (at, note) = self.notes.recv().await.expect("the loop reports");
                if want(&note) {
                    return (at, note);
                }
            }
        }

        fn read(&self) -> Vec<u8> {
            let mut out = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = moshpit_stream::view::read(self.stream.id(), &mut buf);
                out.extend_from_slice(&buf[..n]);
                if n < buf.len() {
                    return out;
                }
            }
        }

        /// Reads the stream until `text` has arrived (virtual time passing).
        async fn read_until(&self, text: &[u8]) -> Vec<u8> {
            let mut seen = Vec::new();
            for _ in 0..2_000 {
                seen.extend(self.read());
                if seen.windows(text.len().max(1)).any(|w| w == text) {
                    return seen;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            panic!(
                "never saw {:?}; got {:?}",
                String::from_utf8_lossy(text),
                String::from_utf8_lossy(&seen)
            );
        }
    }

    /// B613: a send the system refuses for a moment — a full interface
    /// queue (`ENOBUFS`, a paste's burst), a router's host or network
    /// unreachable — keeps the flow; mosh's retransmission carries what it
    /// lost, and every key arrives, in order. It took the socket down and a
    /// fresh one a second later: deaf meanwhile, and a big paste failed at
    /// the same point each time.
    #[tokio::test(start_paused = true)]
    async fn a_send_the_system_refuses_for_a_moment_keeps_the_flow() {
        #[cfg(target_vendor = "apple")]
        const NO_BUFFERS: i32 = 55;
        #[cfg(not(target_vendor = "apple"))]
        const NO_BUFFERS: i32 = 105;
        let errors: [Arc<dyn Fn() -> io::Error + Send + Sync>; 3] = [
            Arc::new(|| io::Error::from_raw_os_error(NO_BUFFERS)),
            Arc::new(|| io::ErrorKind::HostUnreachable.into()),
            Arc::new(|| io::ErrorKind::NetworkUnreachable.into()),
        ];
        for error in errors {
            let (net, end) = fake::network();
            let mut bench = start(net);
            tokio::spawn(EchoServer::new(end).serve());
            bench.until(|n| *n == MoshNote::FirstContact).await;
            bench.net.fail_sends(Some((2, error)));
            let line: Vec<u8> = (0..6000).map(|i| b'a' + (i % 26) as u8).collect();
            let mut end = 0;
            for chunk in line.chunks(500) {
                end += chunk.len() as u64;
                bench
                    .mosh
                    .commands
                    .send(MoshCommand::Keys {
                        bytes: chunk.to_vec(),
                        end,
                    })
                    .unwrap();
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let seen = bench.read_until(&line).await;
            assert!(seen.windows(line.len()).any(|w| w == line.as_slice()));
            assert!(bench.net.sent_up() >= 2, "a send failed along the way");
            assert_eq!(bench.net.opened(), 1, "the flow stayed");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn keys_echo_into_the_stream_in_order() {
        let (net, end) = fake::network();
        let bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        let mut end = 0;
        for chunk in [&b"ls"[..], b" -la", b"\r"] {
            end += chunk.len() as u64;
            bench
                .mosh
                .commands
                .send(MoshCommand::Keys {
                    bytes: chunk.to_vec(),
                    end,
                })
                .unwrap();
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert_eq!(bench.read_until(b"ls -la\r").await, b"ls -la\r");
    }

    #[test]
    fn echo_acks_become_input_offsets() {
        let mut echo = EchoOffsets::default();
        echo.sent(1, 2);
        echo.sent(2, 5);
        echo.sent(4, 9);
        assert_eq!(echo.acked(0), None, "nothing echoed yet");
        assert_eq!(echo.acked(1), Some(2));
        assert_eq!(echo.acked(1), None, "told once");
        assert_eq!(echo.acked(3), Some(5), "state 3 was a resize: up to 2");
        assert_eq!(echo.acked(9), Some(9));
        // Input that never became a state is nobody's to wait for.
        echo.skip(12);
        echo.sent(5, 14);
        assert_eq!(echo.acked(4), Some(12));
        assert_eq!(echo.acked(5), Some(14));
        assert_eq!(echo.acked(2), None, "never backwards");
    }

    /// Reads the stream, marks and all, until `want` holds.
    async fn read_marked_until(
        stream: &Stream,
        want: impl Fn(&[u8], &[(usize, Mark)]) -> bool,
    ) -> (Vec<u8>, Vec<(usize, Mark)>) {
        let (mut bytes, mut marks) = (Vec::new(), Vec::new());
        let mut buf = [0u8; 4096];
        for _ in 0..2_000 {
            loop {
                let (n, mark) = moshpit_stream::view::read_marked(stream.id(), &mut buf);
                bytes.extend_from_slice(&buf[..n]);
                if let Some(mark) = mark {
                    marks.push((bytes.len(), mark));
                    continue;
                }
                if n < buf.len() {
                    break;
                }
            }
            if want(&bytes, &marks) {
                return (bytes, marks);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("never: {:?} {marks:?}", String::from_utf8_lossy(&bytes));
    }

    #[tokio::test(start_paused = true)]
    async fn the_echo_ack_lands_after_the_frame_that_echoed_the_input() {
        let (net, end) = fake::network();
        let bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        let mut end = 0;
        for chunk in [&b"ab"[..], b"cde", b"f"] {
            end += chunk.len() as u64;
            bench
                .mosh
                .commands
                .send(MoshCommand::Keys {
                    bytes: chunk.to_vec(),
                    end,
                })
                .unwrap();
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        let (bytes, marks) = read_marked_until(&bench.stream, |_, marks| {
            marks
                .iter()
                .any(|(_, m)| m.code == crate::tmux_leg::mark::ECHO_ACK && m.arg == 6)
        })
        .await;
        assert_eq!(bytes, b"abcdef");
        let mut last = 0;
        for (at, mark) in &marks {
            assert_eq!(mark.code, crate::tmux_leg::mark::ECHO_ACK);
            assert!(mark.arg > last, "monotonic: {marks:?}");
            last = mark.arg;
            // Never before the bytes it vouches for: the echo of the first
            // `arg` input bytes is already in the stream.
            assert!(*at as i64 >= mark.arg, "{marks:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_dead_return_path_is_reported_at_eight_seconds_without_contact() {
        let (net, end) = fake::network();
        net.drop_down(true);
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        let (at, note) = bench
            .until(|n| matches!(n, MoshNote::ReturnPathDead { .. } | MoshNote::FirstContact))
            .await;
        assert_eq!(
            note,
            MoshNote::ReturnPathDead {
                first_contact: false
            }
        );
        assert!(
            at >= Duration::from_secs(8) && at < Duration::from_millis(8_100),
            "{at:?}"
        );
        assert!(bench.net.sent_up() >= 3, "it kept sending meanwhile");
    }

    /// B402: refusals make the server gone only three or more of them,
    /// spanning three seconds or more, with nothing heard since the first.
    #[test]
    fn refusals_make_the_server_gone_only_in_number_and_over_time() {
        let mut refusals = Refusals::default();
        assert!(!refusals.refused(0));
        assert!(!refusals.refused(100));
        assert!(!refusals.refused(200), "three, but in a moment");
        assert!(refusals.refused(3_000), "four, over three seconds");
        let mut refusals = Refusals::default();
        assert!(!refusals.refused(0));
        assert!(!refusals.refused(3_500), "two, however far apart");
        refusals.heard();
        assert!(!refusals.refused(4_000), "heard from: counted afresh");
        assert!(!refusals.refused(6_000));
        assert!(!refusals.refused(6_900));
        assert!(refusals.refused(7_000));
    }

    /// B402: mosh-server gone after contact (its port refuses every
    /// datagram): the loop says so within seconds and stops. It used to
    /// count the refusals as a moment's complaint for good, sending into
    /// the closed port until the return-path banner.
    #[tokio::test(start_paused = true)]
    async fn a_server_whose_port_refuses_after_contact_is_gone() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        let gone_at = bench.started.elapsed();
        bench.net.refuse(true);
        let (at, note) = bench
            .until(|n| {
                matches!(
                    n,
                    MoshNote::ServerGone | MoshNote::ReturnPathDead { .. } | MoshNote::Finished
                )
            })
            .await;
        assert_eq!(note, MoshNote::ServerGone);
        let after = at - gone_at;
        assert!(
            after >= Duration::from_millis(GONE_AFTER_MS) && after < Duration::from_secs(12),
            "{after:?}"
        );
        let (_, next) = bench
            .until(|n| !matches!(n, MoshNote::Diagnostics(_) | MoshNote::Metrics { .. }))
            .await;
        assert_eq!(next, MoshNote::Finished, "the loop stopped");
    }

    /// A port that refuses from the start is a firewall rejecting mosh's
    /// UDP, not a server gone: dialing again would only loop. The
    /// return-path report (and its offer of SSH) stands.
    #[tokio::test(start_paused = true)]
    async fn refusals_before_contact_are_not_a_server_gone() {
        let (net, end) = fake::network();
        net.refuse(true);
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        let (_, note) = bench
            .until(|n| matches!(n, MoshNote::ServerGone | MoshNote::ReturnPathDead { .. }))
            .await;
        assert_eq!(
            note,
            MoshNote::ReturnPathDead {
                first_contact: false
            }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn silence_after_contact_rebuilds_the_flow_and_reports_after_the_third() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        let cut = bench.started.elapsed();
        bench.net.drop_down(true);
        let (at, note) = bench
            .until(|n| matches!(n, MoshNote::ReturnPathDead { .. }))
            .await;
        assert_eq!(
            note,
            MoshNote::ReturnPathDead {
                first_contact: true
            }
        );
        // Three rebuilds, a liveness check (every 3 s) after 9 s of silence
        // each: a fresh flow per rebuild.
        assert_eq!(bench.net.opened(), 1 + 3);
        let silent = at - cut;
        assert!(
            silent >= Duration::from_secs(9) && silent <= Duration::from_secs(20),
            "{silent:?}"
        );
        // The path comes back: the next datagram lands and typing works.
        bench.net.drop_down(false);
        bench
            .mosh
            .commands
            .send(MoshCommand::Keys {
                bytes: b"back".to_vec(),
                end: 4,
            })
            .unwrap();
        bench.read_until(b"back").await;
    }

    /// B854: while the return path is reported dead, keys typed into it
    /// wait for mosh-server's ack (B618 keeps them until it comes): that is
    /// said, and unsaid once the path heals and the keys are acked.
    #[tokio::test(start_paused = true)]
    async fn typing_into_a_dead_return_path_is_said_to_wait() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        bench.net.drop_down(true);
        let within = Duration::from_secs(60);
        tokio::time::timeout(
            within,
            bench.until(|n| matches!(n, MoshNote::ReturnPathDead { .. })),
        )
        .await
        .expect("the outage is reported");
        bench
            .mosh
            .commands
            .send(MoshCommand::Keys {
                bytes: b"blind".to_vec(),
                end: 5,
            })
            .unwrap();
        let typed = |n: &MoshNote| matches!(n, MoshNote::TypedWaits(_));
        let (_, note) = tokio::time::timeout(within, bench.until(typed))
            .await
            .expect("said");
        assert_eq!(note, MoshNote::TypedWaits(true));
        bench.net.drop_down(false);
        let (_, note) = tokio::time::timeout(within, bench.until(typed))
            .await
            .expect("unsaid");
        assert_eq!(note, MoshNote::TypedWaits(false));
    }

    /// B400: the server heard again after a dead return path is said, once;
    /// the next outage is reported again.
    #[tokio::test(start_paused = true)]
    async fn a_healed_return_path_is_said_and_the_next_outage_reported_again() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        let return_path = |n: &MoshNote| {
            matches!(
                n,
                MoshNote::ReturnPathDead { .. } | MoshNote::ReturnPathAlive
            )
        };
        let within = Duration::from_secs(60);
        for outage in 0..2 {
            bench.net.drop_down(true);
            let (_, note) = tokio::time::timeout(within, bench.until(return_path))
                .await
                .expect("the outage is reported");
            assert_eq!(
                note,
                MoshNote::ReturnPathDead {
                    first_contact: true
                },
                "outage {outage}"
            );
            bench.net.drop_down(false);
            let (_, note) = tokio::time::timeout(within, bench.until(return_path))
                .await
                .expect("the heal is said");
            assert_eq!(note, MoshNote::ReturnPathAlive, "outage {outage}");
        }
        // Heard on and on: said once per outage.
        tokio::time::sleep(Duration::from_secs(5)).await;
        while let Ok((_, note)) = bench.notes.try_recv() {
            assert!(!return_path(&note), "{note:?}");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_servers_goodbye_ends_the_session_after_its_ack() {
        let (net, mut end) = fake::network();
        let mut bench = start(net);
        let first = end.recv().await.unwrap();
        let mut server = EchoServer::new(end);
        server.take(&first);
        bench.until(|n| *n == MoshNote::FirstContact).await;
        server.shut_down();
        // The client acks the shutdown state, then says the session ended.
        let mut acked = false;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            while let Some(datagram) = server.end.try_recv() {
                let instruction = client_instruction(&server.session, &datagram);
                acked |= instruction.ack_num == SHUTDOWN_STATE;
            }
            if acked {
                break;
            }
        }
        assert!(acked, "the shutdown state is acked so mosh-server can quit");
        bench.until(|n| *n == MoshNote::SessionEnded).await;
        bench.until(|n| *n == MoshNote::Finished).await;
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(bench.mosh.task.is_finished());
    }

    #[tokio::test(start_paused = true)]
    async fn a_roam_moves_to_a_fresh_flow_and_the_session_carries_on() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        bench
            .mosh
            .commands
            .send(MoshCommand::Keys {
                bytes: b"a".to_vec(),
                end: 1,
            })
            .unwrap();
        bench.read_until(b"a").await;
        bench.mosh.commands.send(MoshCommand::Roam).unwrap();
        bench
            .mosh
            .commands
            .send(MoshCommand::Keys {
                bytes: b"b".to_vec(),
                end: 2,
            })
            .unwrap();
        bench.read_until(b"b").await;
        assert_eq!(bench.net.opened(), 2);
    }

    /// B362: a scroll over a shell on mosh + tmux pages tmux's history in
    /// copy-mode on the client mosh renders: in with the prefix and `[`
    /// once, PageUp; PageDown only while in it; a page at most every 180 ms.
    #[test]
    fn copy_mode_enters_once_goes_down_only_inside_and_keeps_its_pace() {
        let mut copy = CopyMode::default();
        let prefix = [0x02];
        assert_eq!(
            copy.page(-3, &prefix, 0),
            None,
            "nothing below the live screen"
        );
        assert_eq!(copy.page(3, &prefix, 0), Some(b"\x02[\x1b[5~".to_vec()));
        assert_eq!(
            copy.page(3, &prefix, 100),
            None,
            "a page at most every 180 ms"
        );
        assert_eq!(
            copy.page(3, &prefix, 200),
            Some(b"\x1b[5~".to_vec()),
            "in already"
        );
        assert_eq!(copy.page(-3, &prefix, 400), Some(b"\x1b[6~".to_vec()));
        let mut keys = b"ls".to_vec();
        copy.leave(&mut keys, 450);
        assert_eq!(keys, b"qls", "the next keys leave copy-mode first");
        let mut keys = b"ls".to_vec();
        copy.leave(&mut keys, 460);
        assert_eq!(keys, b"ls", "once");
        assert_eq!(
            copy.page(-3, &prefix, 1000),
            None,
            "out: nothing to page down"
        );
        assert_eq!(
            copy.page(3, &[0x01], 1000),
            Some(b"\x01[\x1b[5~".to_vec()),
            "in again, with the server's own prefix"
        );
    }

    /// B614: the person's own `q` (or Esc) leaves copy-mode alone — it went
    /// out as `qq`, the second one into the shell, Claude, vim.
    #[test]
    fn the_persons_own_q_or_esc_is_the_way_out() {
        for typed in [&b"q"[..], b"\x1b"] {
            let mut copy = CopyMode::default();
            copy.page(3, &[0x02], 0);
            let mut keys = typed.to_vec();
            copy.leave(&mut keys, 50);
            assert_eq!(keys, b"q", "{typed:?}");
            let mut keys = b"ls".to_vec();
            copy.leave(&mut keys, 60);
            assert_eq!(keys, b"ls", "out already");
        }
    }

    /// B614: tmux's word on the pane on screen moves the latch — a pane
    /// switched to that isn't in copy-mode, or one left in it (a redial).
    #[test]
    fn tmuxs_word_moves_the_latch() {
        let mut copy = CopyMode::default();
        copy.page(3, &[0x02], 0);
        copy.observe(true, 100);
        // Another pane on screen, not in copy-mode.
        copy.observe(false, 300);
        let mut keys = b"ls".to_vec();
        copy.leave(&mut keys, 400);
        assert_eq!(keys, b"ls", "no q into the other pane");
        // A fresh loop over a pane left in copy-mode.
        let mut copy = CopyMode::default();
        copy.observe(true, 0);
        let mut keys = b"ls".to_vec();
        copy.leave(&mut keys, 10);
        assert_eq!(keys, b"qls", "out of it first");
    }

    /// B614: a report from before our own keys reached tmux (they go over
    /// mosh, the report over SSH) waits until it has had its second: the
    /// latch stays where our keys put it, then tmux's last word stands.
    #[test]
    fn a_report_from_before_our_keys_waits_its_turn() {
        let mut copy = CopyMode::default();
        copy.page(3, &[0x02], 0);
        copy.observe(false, 100);
        let mut keys = b"ls".to_vec();
        copy.leave(&mut keys, 200);
        assert_eq!(keys, b"qls", "still in, by our own keys");
        let mut copy = CopyMode::default();
        copy.page(3, &[0x02], 0);
        copy.observe(false, 100);
        let mut keys = b"ls".to_vec();
        copy.leave(&mut keys, 1500);
        assert_eq!(keys, b"ls", "tmux never went in: its word stands");
    }

    /// B614: the bench — a scroll, then the person's own `q`: one `q` on
    /// the wire, and the keys after it go to the shell bare.
    #[tokio::test(start_paused = true)]
    async fn the_persons_own_q_after_a_scroll_goes_out_once() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        let commands = &bench.mosh.commands;
        commands
            .send(MoshCommand::CopyScroll {
                lines: 3,
                prefix: vec![0x02],
            })
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        commands
            .send(MoshCommand::Keys {
                bytes: b"q".to_vec(),
                end: 1,
            })
            .unwrap();
        commands
            .send(MoshCommand::Keys {
                bytes: b"ls".to_vec(),
                end: 3,
            })
            .unwrap();
        assert_eq!(bench.read_until(b"ls").await, b"\x02[\x1b[5~qls");
    }

    /// The scroll's keys go out on the session's own lane, and what is
    /// typed next leaves copy-mode before it reaches the shell.
    #[tokio::test(start_paused = true)]
    async fn a_copy_mode_scroll_goes_out_and_the_next_keys_leave_it_first() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        bench
            .mosh
            .commands
            .send(MoshCommand::CopyScroll {
                lines: 3,
                prefix: vec![0x02],
            })
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        bench
            .mosh
            .commands
            .send(MoshCommand::Keys {
                bytes: b"ls".to_vec(),
                end: 2,
            })
            .unwrap();
        assert_eq!(bench.read_until(b"qls").await, b"\x02[\x1b[5~qls");
    }

    /// A wheel for a mouse app after a tick that entered copy-mode (its
    /// flags not read yet) leaves copy-mode first, on the same lane, so
    /// the program gets it; the next one goes alone.
    #[tokio::test(start_paused = true)]
    async fn a_wheel_after_a_copy_mode_tick_leaves_it_first() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        let wheel = b"\x1b[<64;40;12M".to_vec();
        let commands = &bench.mosh.commands;
        commands
            .send(MoshCommand::CopyScroll {
                lines: 3,
                prefix: vec![0x02],
            })
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        commands.send(MoshCommand::Mouse(wheel.clone())).unwrap();
        commands.send(MoshCommand::Mouse(Vec::new())).unwrap();
        commands.send(MoshCommand::Mouse(wheel.clone())).unwrap();
        let mut want = b"\x02[\x1b[5~q".to_vec();
        want.extend_from_slice(&wheel);
        want.extend_from_slice(&wheel);
        assert_eq!(bench.read_until(&want).await, want);
    }

    /// B338: Repaint asks mosh-server for a complete redraw. The width one
    /// narrower goes alone (the server then sends a whole frame at it), as
    /// `Transport::request_full_redraw` does; nothing like it went out
    /// before.
    #[tokio::test(start_paused = true)]
    async fn a_repaint_asks_the_server_for_a_complete_redraw() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        let server = EchoServer::new(end);
        let resizes = server.resizes.clone();
        tokio::spawn(server.serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let narrow = (79, 24);
        assert!(
            !resizes.lock().unwrap().contains(&narrow),
            "{:?}",
            resizes.lock().unwrap()
        );
        bench.mosh.commands.send(MoshCommand::Repaint).unwrap();
        for _ in 0..400 {
            if resizes.lock().unwrap().contains(&narrow) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(
            resizes.lock().unwrap().contains(&narrow),
            "no narrowed width reached the server: {:?}",
            resizes.lock().unwrap()
        );
    }

    /// B619: the return after a long absence replaces the flow and lets
    /// mosh's own sync bring the screen up to date: no forced repaint. It
    /// sent the width one narrower and the real one back, so the remote
    /// program got two size changes and full-screen ones (Claude Code)
    /// redrew twice; the core keeps its screen through the suspension and
    /// mosh diffs from the acked state, so nothing needed it. The person's
    /// Repaint still asks for one.
    #[tokio::test(start_paused = true)]
    async fn a_long_return_replaces_the_flow_without_resizing() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        let server = EchoServer::new(end);
        let resizes = server.resizes.clone();
        tokio::spawn(server.serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let before = resizes.lock().unwrap().len();
        bench
            .mosh
            .commands
            .send(MoshCommand::Resume { force: true })
            .unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(bench.net.opened(), 2, "a fresh flow");
        assert_eq!(
            resizes.lock().unwrap()[before..],
            [],
            "no size changes reached the program"
        );
        // Still talking: keys typed after the return echo.
        bench
            .mosh
            .commands
            .send(MoshCommand::Keys {
                bytes: b"ok".to_vec(),
                end: 2,
            })
            .unwrap();
        bench.read_until(b"ok").await;
    }

    /// B618: keys the server hasn't acked are never dropped while the
    /// session is the same one: a silence of 20 s (past the 10 s TTL the
    /// app had) and they still arrive, in order, as mosh-client delivers
    /// them. They were held, then dropped without a word.
    #[tokio::test(start_paused = true)]
    async fn keys_wait_out_a_long_silence_and_arrive() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        bench.net.drop_up(true);
        bench
            .mosh
            .commands
            .send(MoshCommand::Keys {
                bytes: b"late".to_vec(),
                end: 4,
            })
            .unwrap();
        tokio::time::sleep(Duration::from_secs(20)).await;
        bench.net.drop_up(false);
        bench.read_until(b"late").await;
    }

    #[tokio::test(start_paused = true)]
    async fn close_stops_the_loop() {
        let (net, end) = fake::network();
        let mut bench = start(net);
        tokio::spawn(EchoServer::new(end).serve());
        bench.until(|n| *n == MoshNote::FirstContact).await;
        bench.mosh.commands.send(MoshCommand::Close).unwrap();
        bench.until(|n| *n == MoshNote::Finished).await;
        let sent = bench.net.sent_up();
        tokio::time::sleep(Duration::from_secs(30)).await;
        assert_eq!(bench.net.sent_up(), sent, "nothing after the close");
    }

    #[test]
    fn resize_coalescer_buffers_matching_mosh_frames_losslessly_and_passes_old_size_diffs() {
        let mut coalescer = ResizeCoalescer::new((80, 25));

        // First painted frame establishes live state (shell prompt near top, row 4).
        let initial = coalescer
            .on_host_frame((80, 25), Some(4), b"initial".to_vec(), None, 900)
            .expect("initial frame passes through");
        assert!(!initial.apply_deferred_resize);
        assert_eq!(initial.bytes, b"initial");

        // Request resize to (80, 45).
        assert_eq!(coalescer.request_resize(80, 45, 1000), None);
        assert_eq!(coalescer.next_deadline(), Some(1700));

        // t=1010: in-flight old-size (80, 25) diff passes through immediately.
        let old_diff = coalescer
            .on_host_frame((80, 25), Some(4), b"[old-diff]".to_vec(), Some(10), 1010)
            .expect("old-size diff must pass through");
        assert!(!old_diff.apply_deferred_resize);
        assert_eq!(old_diff.bytes, b"[old-diff]");
        assert_eq!(old_diff.echo_ack, Some(10));

        // t=1030: pre-SIGWINCH full-screen redraw at new size (80, 45) is held for settle.
        assert_eq!(
            coalescer.on_host_frame((80, 45), Some(4), b"[pre-sigwinch]".to_vec(), None, 1030),
            None
        );
        assert_eq!(coalescer.next_deadline(), Some(1160));

        // t=1085: post-SIGWINCH diff arrives and appends losslessly, extending settle by 60ms.
        assert_eq!(
            coalescer.on_host_frame((80, 45), Some(4), b"[post-diff]".to_vec(), Some(42), 1085),
            None
        );
        assert_eq!(coalescer.next_deadline(), Some(1145));
        assert_eq!(coalescer.flush_if_due(1144), None);

        // t=1145: deadline expires -> emits ApplyDeferredResize then all bytes in order + echo_ack.
        let settled = coalescer
            .flush_if_due(1145)
            .expect("settled chunk fires at deadline");
        assert!(settled.apply_deferred_resize);
        assert_eq!(settled.bytes, b"[pre-sigwinch][post-diff]");
        assert_eq!(settled.echo_ack, Some(42));
        assert_eq!(coalescer.next_deadline(), None);

        // Duplicate resize to same (80, 45) immediately emits ApplyDeferredResize.
        let dup = coalescer
            .request_resize(80, 45, 1200)
            .expect("same-size resize must release immediately");
        assert!(dup.apply_deferred_resize);
        assert!(dup.bytes.is_empty());
    }

    #[test]
    fn resize_coalescer_waits_through_half_empty_and_all_blank_grow_frames() {
        let mut coalescer = ResizeCoalescer::new((80, 25));
        // Full-screen TUI with footer anchored at the bottom row (24).
        let initial = coalescer
            .on_host_frame((80, 25), Some(24), b"tui-25".to_vec(), None, 900)
            .expect("initial frame passes through");
        assert_eq!(initial.bytes, b"tui-25");

        // Keyboard dismiss grows to 46 rows.
        assert_eq!(coalescer.request_resize(80, 46, 1000), None);

        // t=1030: first new-size frame still ends at row 24 (bottom half black) -> hold 350ms.
        assert_eq!(
            coalescer.on_host_frame((80, 46), Some(24), b"[half-empty]".to_vec(), None, 1030),
            None
        );
        assert_eq!(coalescer.flush_if_due(1160), None);

        // t=1250: mosh samples an intermediate all-blank clear frame -> keep waiting.
        assert_eq!(
            coalescer.on_host_frame((80, 46), None, b"[clear-blank]".to_vec(), None, 1250),
            None
        );
        assert_eq!(coalescer.flush_if_due(1280), None);

        // t=1290: full 46-row repaint lands (footer at row 45) -> flush 60ms later at t=1350.
        assert_eq!(
            coalescer.on_host_frame((80, 46), Some(45), b"[full-46]".to_vec(), None, 1290),
            None
        );
        assert_eq!(coalescer.flush_if_due(1349), None);
        let settled = coalescer
            .flush_if_due(1350)
            .expect("complete repaint must release atomically after short settle");
        assert!(settled.apply_deferred_resize);
        assert_eq!(settled.bytes, b"[half-empty][clear-blank][full-46]");
    }

    #[test]
    fn resize_coalescer_holds_collapsed_single_row_frame_on_portrait_to_landscape_shrink() {
        let mut coalescer = ResizeCoalescer::new((69, 50));
        let initial = coalescer
            .on_host_frame((69, 50), Some(49), b"portrait-50".to_vec(), None, 900)
            .expect("initial frame passes through");
        assert_eq!(initial.bytes, b"portrait-50");

        // Rotate portrait (69x50) -> landscape (120x22).
        assert_eq!(coalescer.request_resize(120, 22, 1000), None);

        // t=1030: mosh samples an intermediate clear leaving only row 0 ("esc to cancel").
        assert_eq!(
            coalescer.on_host_frame((120, 22), Some(0), b"[collapsed-row0]".to_vec(), None, 1030),
            None
        );
        // Must NOT flush at +130ms (t=1160); Wait up to ~350ms for the full landscape repaint.
        assert_eq!(coalescer.flush_if_due(1160), None);

        // t=1180: full landscape repaint lands (bottom at row 21) -> settle 60ms later at t=1240.
        assert_eq!(
            coalescer.on_host_frame((120, 22), Some(21), b"[full-22]".to_vec(), None, 1180),
            None
        );
        assert_eq!(coalescer.flush_if_due(1239), None);
        let settled = coalescer
            .flush_if_due(1240)
            .expect("complete landscape repaint must release atomically after settle");
        assert!(settled.apply_deferred_resize);
        assert_eq!(settled.bytes, b"[collapsed-row0][full-22]");
    }

    #[test]
    fn resize_coalescer_holds_bottom_third_blank_frame_on_landscape_to_portrait_grow() {
        let mut coalescer = ResizeCoalescer::new((120, 22));
        let initial = coalescer
            .on_host_frame((120, 22), Some(21), b"landscape-22".to_vec(), None, 900)
            .expect("initial frame passes through");
        assert_eq!(initial.bytes, b"landscape-22");

        // Rotate landscape (120x22) -> portrait (69x50).
        assert_eq!(coalescer.request_resize(69, 50, 1000), None);

        // t=1030: intermediate frame draws top 32 rows (0..=31 >= 22), leaving bottom 18 rows black.
        assert_eq!(
            coalescer.on_host_frame((69, 50), Some(31), b"[partial-32]".to_vec(), None, 1030),
            None
        );
        // Must NOT flush at +130ms (t=1160).
        assert_eq!(coalescer.flush_if_due(1160), None);

        // t=1180: full portrait repaint with bottom footer at row 49 lands -> flush at t=1240.
        assert_eq!(
            coalescer.on_host_frame((69, 50), Some(49), b"[full-50]".to_vec(), None, 1180),
            None
        );
        assert_eq!(coalescer.flush_if_due(1239), None);
        let settled = coalescer
            .flush_if_due(1240)
            .expect("complete portrait repaint must release atomically after settle");
        assert!(settled.apply_deferred_resize);
        assert_eq!(settled.bytes, b"[partial-32][full-50]");
    }
}

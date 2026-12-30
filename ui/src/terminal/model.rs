//! What the terminal screen shows, as the host posts it.
//!
//! The host owns the session (`SessionHub.ActiveSession`, on either session
//! path: the Swift transports or the Rust core's, whose controllers mirror
//! the Swift ones' observable models) and the screen's own lifecycle state
//! (whether it has ever been live, the keyboard the person asked for, the
//! sheets it presents). It reads them as `TerminalScreen.swift` does and
//! posts what the chrome draws, already decided where the decision is the
//! session's (which cover is up, which breadcrumb plan holds, which banner
//! wins the slot): the page lays it out and animates it, and tells the host
//! what the person does ([`super::Intent`]).
//!
//! Four messages, so a change redraws only its part:
//!
//! - `{"op": "chrome", …}` ([`Chrome`]): the top bar, the cover over the
//!   pane, what the pane area holds, the banner, the notice, the link chip.
//! - `{"op": "bar", …}` ([`Bar`]): the shortcut bar.
//! - `{"op": "dictation", …}` ([`Dictation`]) and `{"op": "level", …}`: the
//!   voice input panel and its meter.
//! - `{"op": "attachment", …}` ([`Attachment`]), `{"op": "preview", …}`
//!   ([`Preview`]): the image upload panel and a host file's preview panel.
//! - `{"op": "switcher", …}` ([`Switcher`]) and `{"op": "swipe", …}`: the
//!   session's panes a sideways swipe walks, and a swipe under way
//!   ([`super::switcher`]).

use serde::{Deserialize, Serialize};

/// The transport's state (`TransportConnState`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkState {
    #[default]
    Live,
    Connecting,
    Reconnecting,
    Offline,
}

/// The transport pill's kind (`TransportPillKind`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PillKind {
    #[default]
    Ssh,
    Mosh,
    /// mosh on a new network path.
    MoshRoaming,
}

/// The multiplexer a connection runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mux {
    #[default]
    None,
    Tmux,
    Herdr,
}

impl Mux {
    /// What the bar calls it.
    pub fn label(self) -> &'static str {
        match self {
            Mux::None => "",
            Mux::Tmux => "tmux",
            Mux::Herdr => "herdr",
        }
    }
}

/// An agent's signal in the pane crumb (`AgentSignal`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Signal {
    /// Waiting on a human: the whole crumb turns amber.
    Attention,
    Working,
    Done,
}

/// The breadcrumb's plan (`BreadcrumbPlan`), as the host decided it holds:
/// the live tree's once it is whole, else the last one kept while the
/// connection comes back.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Crumbs {
    pub session: String,
    /// The pane carries an agent: the session crumb may give up its text
    /// (keep only its icon) when three full segments do not fit the bar.
    #[serde(default)]
    pub squeezable: bool,
    pub window: String,
    /// No pane crumb without an active pane.
    #[serde(default)]
    pub pane: Option<String>,
    #[serde(default)]
    pub signal: Option<Signal>,
    /// What VoiceOver reads for the pane crumb (its title and what the dot
    /// means).
    #[serde(default)]
    pub pane_label: Option<String>,
    /// The multiplexer's icons (`MultiplexerVocabulary`).
    pub session_icon: String,
    pub window_icon: String,
    /// The live tree's: tappable. Otherwise the remembered one, dimmed and
    /// inert while the connection comes back.
    #[serde(default = "yes")]
    pub live: bool,
    /// What the plan was made from: every session, the active window and
    /// pane, the pane's stamp. With it the segments are named by Home's
    /// rules ([`Crumbs::names`]); without it, the strings above.
    #[serde(default)]
    pub tree: Option<crate::home::model::Control>,
}

fn yes() -> bool {
    true
}

/// What a window is called (UI-DESIGN §6.1, the naming rules): its own
/// name when someone gave it one, else the folder its pane works in. None
/// when it has neither: the caller says the window's number, or what runs
/// in it. tmux's automatic name ("2.1.322", "zsh", "claude") is no name.
pub fn project_name(window_name: &str, command: &str, path: Option<&str>) -> Option<String> {
    use crate::home::model::{folder_name, is_unnamed_window};
    let name = window_name.trim();
    if is_unnamed_window(name, command) {
        path.and_then(folder_name)
    } else {
        Some(name.to_owned())
    }
}

/// An agent running on another connected host, shown in Overview's global
/// `Agents` scope (`Switcher::remote_agents`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct RemoteAgent {
    pub connection: String,
    pub host: String,
    pub pane: String,
    pub title: String,
    pub agent: String,
    pub state: String,
    pub since: Option<f64>,
    pub path: Option<String>,
    pub window_index: Option<i64>,
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// `{"op": "switcher", …}`: what a sideways swipe walks (`switcher.rs`),
/// plus cross-host agent entries for the unified overview (`overview.rs`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Switcher {
    /// The live session's tree, whole: every window and pane of the active
    /// session and their stamps (the breadcrumb's is trimmed to the active
    /// pane). None while there is no live multiplexer: no swipe then.
    pub tree: Option<crate::home::model::Control>,
    /// The swipe's one-time hint was shown on this device already.
    pub hint_seen: bool,
    /// Agents running on other connected hosts.
    pub remote_agents: Vec<RemoteAgent>,
}

/// The breadcrumb's three names (UI-DESIGN §6.3): `session › project ›
/// agent` — `train › trainer › claude`, not `0 › 1:2.1.322 › claude`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    pub session: String,
    /// The window's own name when someone gave it one, else the folder
    /// the pane works in, else the window's number; its number too when
    /// either would say the session's name again (B650).
    pub project: String,
    /// The project is the window's number: the bar shows the window's
    /// symbol before it, and says the multiplexer's word ("Tab 1").
    pub project_numbered: bool,
    /// The agent the pane runs, else its program (no pane crumb without an
    /// active pane).
    pub pane: Option<String>,
    /// What VoiceOver reads for the pane crumb.
    pub pane_label: Option<String>,
}

impl Crumbs {
    /// The segments' names; `agent` is the word for an agent no stamp
    /// names. Each falls back to the host's string where the tree can't
    /// tell (no tree, a pane it doesn't hold).
    pub fn names(&self, agent: &str) -> Names {
        use crate::home::model::pane_title;
        let mut names = Names {
            session: self.session.clone(),
            project: self.window.clone(),
            project_numbered: false,
            pane: self.pane.clone(),
            pane_label: self.pane_label.clone().or_else(|| self.pane.clone()),
        };
        let Some(tree) = &self.tree else {
            return names;
        };
        let session = tree
            .active_session
            .as_deref()
            .and_then(|id| tree.sessions.iter().find(|s| s.id == id));
        if let Some(session) = session {
            names.session = tree.session_display_name(session);
        }
        let Some(pane) = tree
            .active_pane
            .as_deref()
            .and_then(|id| tree.panes.iter().find(|p| p.id == id))
        else {
            return names;
        };
        if let Some(window) = tree.windows.iter().find(|w| w.id == pane.window) {
            let project = project_name(&window.name, &pane.command, pane.path.as_deref());
            // Never the session's name twice: `moshpit › moshpit › claude`
            // for a herdr workspace named after its folder (B650).
            let session = session.map_or("", |s| s.name.as_str());
            match crate::home::model::beside_session(project, session) {
                Some(project) => names.project = project,
                None => {
                    names.project = window.index.to_string();
                    names.project_numbered = true;
                }
            }
        }
        let title = pane_title(tree, pane, agent);
        let who = title
            .agent
            .or_else(|| (!title.program.is_empty()).then_some(title.program));
        if let Some(who) = who {
            // The host's label is its title and what the dot means: the
            // name changes, the meaning stays.
            names.pane_label = match (&self.pane, &self.pane_label) {
                (Some(old), Some(label)) if label.starts_with(old.as_str()) => {
                    Some(format!("{who}{}", &label[old.len()..]))
                }
                _ => Some(who.clone()),
            };
            names.pane = Some(who);
        }
        names
    }
}

/// What covers the pane.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CoverKind {
    /// Nothing: a live pane, and a first connect too (no poster, B657: the
    /// bar's transport pill says it connects).
    #[default]
    None,
    /// A reconnect's veil over the kept frame (`ReconnectVeil`).
    Veil,
    /// Another device holds the window's size (`SizeFollowVeil`).
    Follow,
    /// Another client picked another pane in the window shown: the phone
    /// keeps its own, a tap taking it back (B587).
    PaneFollow,
}

/// The cover over the pane and what it says.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Cover {
    pub kind: CoverKind,
    /// The phase it announces (once the transport is back it keeps the
    /// phase it covered).
    pub state: LinkState,
    /// The server ended the session (the veil says so, calmly).
    pub ended: bool,
    /// Who holds the window's size ("iPad", "iPhone").
    pub owner: Option<String>,
    /// The cover takes the touches: the follower's card (its button).
    pub touches: bool,
}

/// What the pane area holds, under the cover.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Content {
    /// No session yet: the terminal's background.
    #[default]
    None,
    /// The terminal (the host's view in the slot).
    Terminal,
    /// A reconnect with no frame to keep: the bare background.
    Blank,
    /// The multiplexer has no session to show: its empty state.
    Empty,
}

/// The multiplexer's empty state (`MultiplexerEmptyStateView`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Empty {
    pub mux: Mux,
    /// The binary is not on the host (else: no sessions).
    pub missing: bool,
    /// The host has the answer already (the binary is known missing, the
    /// server said it has no session or no server): it shows at once. Else
    /// the empty state waits out the attach handshake's seconds first,
    /// in case the session is only on its way (SwiftUI's `startsSettled`).
    pub settled: bool,
    /// The vocabulary's words: "Session", "session", "sessions".
    pub session: String,
    pub session_lower: String,
    pub sessions_lower: String,
}

/// What the dependency a degraded session lacks is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Missing {
    Tmux,
    Herdr,
    MoshServer,
}

/// The one banner under the top bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Banner {
    /// mosh's UDP return path is dead (`MoshReturnPathBannerView`).
    /// `typed`: what the person typed meanwhile waits for mosh-server and
    /// goes once the connection is back (B618, B854).
    ReturnPath {
        #[serde(default)]
        typed: bool,
        /// Through a jump host with mosh's UDP on a route of its own
        /// (`direct`, `viaJump`): the banner says whose ports to check.
        /// None: not through one.
        #[serde(default)]
        route: Option<crate::connection_form::JumpRoute>,
        /// The UDP range to check, as Settings says it ("60000–61000").
        #[serde(default)]
        ports: String,
    },
    /// mosh is roaming to a new network path (`RoamBanner`).
    Roam {
        #[serde(default)]
        srtt: Option<f64>,
        #[serde(default)]
        history: Vec<f64>,
    },
    /// The session runs at less than asked (`HostBannerView`).
    /// `installing`: the missing package is being installed (the host saw
    /// the installer run, or the person ran Install Assist's command); the
    /// host reconnects on its own once it is in.
    Degrade {
        missing: Missing,
        #[serde(default)]
        installing: bool,
    },
}

/// A transient notice from the multiplexer (a failed command, herdr's
/// words about its pane), with a remedy the person may take.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Notice {
    pub text: String,
    #[serde(default)]
    pub action: Option<String>,
}

/// Previous pane/host focus for one-tap Ping-Pong return.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct ReturnTarget {
    pub connection: String,
    pub host: String,
    pub pane: Option<String>,
    pub label: String,
}

/// `{"op": "chrome", …}`: everything but the shortcut bar and the panels.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Chrome {
    /// The connection's name (`displayName`), user, host and SSH port.
    pub name: String,
    pub user: String,
    pub host: String,
    pub port: u32,
    /// It runs over mosh.
    pub mosh: bool,
    /// The connection goes through a jump host: SSH only, so the pill has
    /// no transport to switch to (F1).
    pub jump: bool,
    /// The connection goes through a jump host and dials mosh over a route
    /// of its own: the pill and the banner offer a normal switch to SSH
    /// (which sets the route back to SSH).
    pub jump_mosh: bool,
    /// Saved as mosh, dialled over SSH because it goes through a jump host
    /// on the SSH route: the terminal says so once.
    pub jump_ssh: bool,
    pub mux: Mux,
    /// The leading button toggles the iPad's sidebar instead of going back.
    pub sidebar: bool,
    pub pill: PillKind,
    pub state: LinkState,
    pub crumbs: Option<Crumbs>,
    pub cover: Cover,
    pub content: Content,
    pub empty: Option<Empty>,
    pub banner: Option<Banner>,
    pub notice: Option<Notice>,
    /// The host of a URL just copied in the terminal: the "open link" chip.
    pub link: Option<String>,
    /// iPad landscape: the chrome trims (top bar 40, shortcut bar 38).
    pub compact: bool,
    /// A protocol switch (mosh ⇄ SSH) is under way, from its confirm until
    /// the new session's first frame is uncovered: nothing on the page
    /// moves. Its veil comes and goes at once (its capsule too), the
    /// breadcrumb dims and comes back at once, a banner leaves at once (the
    /// owner: 「mosh 切换 ssh 有个动画 我们直接去掉」). Ordinary drops and
    /// resumes keep their motion.
    pub still: bool,
    /// What lies outside the shown terminal's grid when it isn't the
    /// terminal theme's background, `#RRGGBB` (B496): the colour the grid
    /// shows at its edges (herdr paints its own). The page's ground, the
    /// bar's strip and the panels take it, as the terminal's margins do.
    pub ground: Option<String>,
    /// Another host has an agent waiting (`Needs you`): lights an amber
    /// badge on the back button.
    pub other_attention: bool,
    /// Number of agents waiting for attention in other panes or other hosts.
    pub other_attention_count: u32,
    /// Number of agents currently working in other panes or other hosts.
    pub other_working: u32,
    /// When set by the host, tapping the transport pill opens the unified
    /// connection health & actions card instead of jumping straight to the
    /// protocol switch sheet.
    pub health_card: bool,
    /// The terminal is scrolled up into scrollback: show floating jump-to-
    /// bottom and find actions above the shortcut bar.
    pub scrolled_up: bool,
    /// Transient voice safety notice (e.g. when Send was downgraded to
    /// Insert because the transcript finalized differently): offers a
    /// quick Send Return button.
    pub voice_notice: Option<String>,
    /// Previous pane/host focus offered in the Ping-Pong return strip.
    pub return_target: Option<ReturnTarget>,
    /// Optimistic protocol target while switching transports (`"mosh"` / `"ssh"`),
    /// bypassing the pill's label debounce.
    #[serde(default)]
    pub switching_to: Option<PillKind>,
}

/// A chip of the shortcut bar, from the shortcut store.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Chip {
    /// What the host knows it by.
    pub id: String,
    pub kind: ChipKind,
    /// The keycap's text (`chipLabel`).
    #[serde(default)]
    pub label: String,
}

/// What a chip is (`TerminalShortcut.Kind`, as the bar draws it).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChipKind {
    /// A single key or a combination: sends on a tap, repeats while held.
    #[default]
    Key,
    /// Text or a sequence: sends on a tap.
    Text,
    /// Sticky ctrl.
    Ctrl,
    Paste,
    /// Browse the pane's working directory.
    Files,
    /// The photo picker; its long press is a menu.
    Image,
    Mic,
    /// The four-zone arrow cluster.
    Arrows,
    /// The joystick.
    Dpad,
    /// The scroll thumb.
    Scroll,
}

/// The image chip's menu.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct ImageMenu {
    /// The clipboard holds an image.
    pub clipboard: bool,
    /// The device has a camera.
    pub camera: bool,
    /// The images sent this session, oldest first.
    pub sent: Vec<SentImage>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SentImage {
    pub id: String,
    pub number: u32,
    pub filename: String,
}

/// `{"op": "bar", …}`: the shortcut bar.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Bar {
    pub chips: Vec<Chip>,
    /// The keyboard is down (the toggle offers to show it).
    pub keyboard_down: bool,
    pub ctrl_armed: bool,
    /// Voice input is on in Settings: the mic chip shows.
    pub voice: bool,
    /// A dictation session is up.
    pub mic_active: bool,
    pub image: ImageMenu,
    /// Host-reconciled keyboard overlap (in points) when native keyboard
    /// tracking lags across rotation or hide (`None` defers to NSH's
    /// `keyboard_height()` so normal keyboard motion rides `LayoutCurve::Keyboard`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyboard_inset: Option<f32>,
}

/// The voice panel's phase (`VoiceDictationController.Phase`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase", deny_unknown_fields)]
pub enum DictationPhase {
    #[default]
    Starting,
    Downloading {
        progress: f64,
    },
    Loading,
    Listening,
    /// Recording stopped on the user's tap: transcript stays in the panel
    /// for review or lightweight edits before Insert / Send.
    Paused,
    Finishing,
    Interrupted,
    /// It failed: what to tell the person, and whether Settings can fix it
    /// (a permission was denied).
    Failed {
        message: String,
        #[serde(default)]
        settings: bool,
    },
}

/// One engine or language option in the dictation header's quick-switch menu.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct DictationOption {
    pub id: String,
    pub title: String,
    pub selected: bool,
}

/// `{"op": "dictation", …}`: the voice panel (`DictationOverlayView`); a
/// `null` `panel` takes it away.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Dictation {
    pub phase: DictationPhase,
    /// The engine and language in use.
    pub engine: String,
    /// What is settled, and the engine's live guess after it, carrying the
    /// space (if any) that goes between them: drawn side by side they are
    /// exactly the text Insert types.
    pub finalized: String,
    pub volatile: String,
    /// Insert and Send are offered.
    pub insertable: bool,
    /// Quick-switch options for the engine/language badge menu.
    pub engines: Vec<DictationOption>,
    /// Failure was caused by a missing Whisper model: offer Download model
    /// and optional one-shot Apple fallback.
    pub no_model: bool,
    pub can_fallback_apple: bool,
    /// TinyASR detected end-of-turn and is in the auto-settle grace window.
    #[serde(default)]
    pub eou_settling: bool,
    /// Session started via Push-to-Talk hold on the mic key.
    #[serde(default)]
    pub hold_to_talk: bool,
}

/// The image panel's phase (`ImageAttachmentController.Phase`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase", deny_unknown_fields)]
pub enum AttachmentPhase {
    #[default]
    Processing,
    Uploading {
        fraction: f64,
    },
    Ready,
    Failed {
        message: String,
    },
}

/// One image on its way.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Thumbnail {
    pub id: String,
    /// It landed on the host.
    pub landed: bool,
    /// The session number it can be inserted by again.
    pub number: Option<u32>,
}

/// `{"op": "attachment", …}`: the image panel
/// (`ImageAttachmentOverlayView`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Attachment {
    pub phase: AttachmentPhase,
    pub images: Vec<Thumbnail>,
    /// The images' size, in the system's words ("2.4 MB").
    pub size: Option<String>,
}

/// The preview panel's phase (`RemotePreviewModel.Phase`, the ones the
/// panel shows).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase", deny_unknown_fields)]
pub enum PreviewPhase {
    #[default]
    Opening,
    Downloading {
        fraction: f64,
        #[serde(default)]
        size: Option<String>,
    },
    /// A large file: download it?
    Confirm {
        size: String,
    },
    Failed {
        message: String,
    },
}

/// `{"op": "preview", …}`: a host file on its way to the preview
/// (`RemotePreviewHUD`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Preview {
    pub phase: PreviewPhase,
    pub name: String,
    /// The SF Symbol of its kind.
    pub symbol: String,
}

/// mosh's live counters (`MoshDiagnostics`): what came in, what was
/// applied, what went out and whether the server acknowledged it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Counters {
    pub datagrams: u64,
    pub applied: u64,
    pub parse_fails: u64,
    pub gaps: u64,
    pub sent: u64,
    pub user: u64,
    pub acked: u64,
    /// The UDP flow's state (`ready` when it is fine).
    pub channel: String,
    /// Input waits for the server's first answer.
    #[serde(default)]
    pub held: bool,
}

/// `{"op": "diagnostics", …}`: the connection health & diagnostics popover,
/// hung from the pill while the host shows it (`counters` null: nothing
/// came in yet).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Diagnostics {
    pub shown: bool,
    pub counters: Option<Counters>,
    /// Whether the session uses mosh (defaults to true so older diagnostic
    /// messages without this field still render the mosh counters header).
    #[serde(default = "yes")]
    pub mosh: bool,
    pub state: LinkState,
    pub pill: PillKind,
    /// Smoothed round-trip time in milliseconds, when known.
    pub srtt: Option<u32>,
    /// Unix epoch seconds when the connection became live, when known.
    #[serde(default)]
    pub connected_at: Option<u64>,
    /// Whether the unified health card actions should be offered.
    pub can_switch: bool,
    pub can_setup: bool,
    pub can_reconnect: bool,
    /// Target transport when a switch is already in flight.
    #[serde(default)]
    pub switching_to: Option<PillKind>,
}

impl Default for Diagnostics {
    fn default() -> Self {
        Self {
            shown: false,
            counters: None,
            mosh: true,
            state: LinkState::Live,
            pill: PillKind::Ssh,
            srtt: None,
            connected_at: None,
            can_switch: false,
            can_setup: false,
            can_reconnect: false,
            switching_to: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chrome_reads_with_what_it_leaves_out_defaulted() {
        let chrome: Chrome = serde_json::from_str(
            r#"{"name":"studio","user":"cluas","host":"studio.local","port":22,"mux":"tmux",
                "pill":"mosh","state":"reconnecting",
                "crumbs":{"session":"moshpit","window":"2:agents","pane":"claude","signal":"attention",
                          "sessionIcon":"square.stack.3d.up","windowIcon":"macwindow"},
                "cover":{"kind":"veil","state":"reconnecting"},"content":"terminal",
                "banner":{"kind":"degrade","missing":"moshServer"}}"#,
        )
        .unwrap();
        assert_eq!(chrome.mux, Mux::Tmux);
        assert_eq!(chrome.pill, PillKind::Mosh);
        let crumbs = chrome.crumbs.unwrap();
        assert!(crumbs.live, "a plan is live unless the host says not");
        assert_eq!(crumbs.signal, Some(Signal::Attention));
        assert_eq!(chrome.cover.kind, CoverKind::Veil);
        assert_eq!(
            chrome.banner,
            Some(Banner::Degrade {
                missing: Missing::MoshServer,
                installing: false,
            })
        );
        assert!(serde_json::from_str::<Chrome>(r#"{"colour":1}"#).is_err());
    }

    fn tree(json: &str) -> crate::home::model::Control {
        serde_json::from_str(json).unwrap()
    }

    fn crumbs(tree: Option<crate::home::model::Control>) -> Crumbs {
        Crumbs {
            session: "0".into(),
            window: "1:2.1.322".into(),
            pane: Some("claude".into()),
            pane_label: Some("claude, needs you".into()),
            signal: Some(Signal::Attention),
            session_icon: "square.stack.3d.up".into(),
            window_icon: "macwindow".into(),
            live: true,
            tree,
            ..Crumbs::default()
        }
    }

    #[test]
    fn the_breadcrumb_says_session_project_agent() {
        // tmux named the window after Claude Code's version: the project is
        // the folder the pane works in.
        let auto = tree(
            r#"{"mux":"tmux","attached":true,"sessions":[{"id":"$0","name":"train"}],
                "windows":[{"id":"@1","session":"$0","index":1,"name":"2.1.322","paneCount":1}],
                "panes":[{"id":"%3","window":"@1","index":0,"command":"2.1.322","path":"/home/cluas/src/trainer"}],
                "hooks":[{"pane":"%3","state":"attention","agent":"claude"}],
                "activeSession":"$0","activeWindow":"@1","activePane":"%3"}"#,
        );
        let names = crumbs(Some(auto)).names("agent");
        assert_eq!(
            (
                names.session.as_str(),
                names.project.as_str(),
                names.pane.as_deref()
            ),
            ("train", "trainer", Some("claude"))
        );
        assert_eq!(names.pane_label.as_deref(), Some("claude, needs you"));
        // A window someone named keeps its name; no path, no name: its number.
        let named = tree(
            r#"{"mux":"tmux","attached":true,"sessions":[{"id":"$0","name":"0"}],
                "windows":[{"id":"@1","session":"$0","index":2,"name":"api","paneCount":1},
                           {"id":"@2","session":"$0","index":3,"name":"zsh","paneCount":1}],
                "panes":[{"id":"%3","window":"@1","index":0,"command":"zsh"}],
                "activeSession":"$0","activeWindow":"@1","activePane":"%3"}"#,
        );
        let names = crumbs(Some(named.clone())).names("agent");
        assert_eq!(
            (names.project.as_str(), names.pane.as_deref()),
            ("api", Some("zsh"))
        );
        let mut bare = named;
        bare.active_pane = Some("%4".into());
        bare.panes.push(
            serde_json::from_str(r#"{"id":"%4","window":"@2","index":0,"command":"zsh"}"#).unwrap(),
        );
        assert_eq!(crumbs(Some(bare)).names("agent").project, "3");
        // No tree: the host's strings, as before.
        let plain = crumbs(None).names("agent");
        assert!(!plain.project_numbered);
        assert_eq!(
            (plain.session.as_str(), plain.project.as_str()),
            ("0", "1:2.1.322")
        );
    }

    #[test]
    fn the_session_is_never_named_twice() {
        // B650, the owner's herdr: the workspace is named after its folder,
        // its tab ("1", herdr's default) works there.
        let herdr = tree(
            r#"{"mux":"herdr","attached":true,"sessions":[{"id":"wV","name":"moshpit"}],
                "windows":[{"id":"wV:t3","session":"wV","index":1,"name":"1","paneCount":1}],
                "panes":[{"id":"wV:p4","window":"wV:t3","index":0,"command":"claude",
                          "path":"/Users/dev/code/moshpit"}],
                "hooks":[{"pane":"wV:p4","state":"working","agent":"claude"}],
                "activeSession":"wV","activeWindow":"wV:t3","activePane":"wV:p4"}"#,
        );
        let names = crumbs(Some(herdr)).names("agent");
        assert_eq!(
            (
                names.session.as_str(),
                names.project.as_str(),
                names.pane.as_deref()
            ),
            ("moshpit", "1", Some("claude")),
            "not moshpit › moshpit › claude"
        );
        assert!(
            names.project_numbered,
            "the bar puts the tab's symbol by it"
        );
        // A tmux session named after its repo, the window tmux named after
        // its program, the pane working in the repo; case aside.
        let tmux = tree(
            r#"{"mux":"tmux","attached":true,"sessions":[{"id":"$2","name":"Moshpit "}],
                "windows":[{"id":"@4","session":"$2","index":3,"name":"2.1.322","paneCount":1}],
                "panes":[{"id":"%9","window":"@4","index":0,"command":"2.1.322",
                          "path":"/home/dev/code/moshpit"}],
                "activeSession":"$2","activeWindow":"@4","activePane":"%9"}"#,
        );
        let names = crumbs(Some(tmux)).names("agent");
        assert_eq!(
            (names.project.as_str(), names.project_numbered),
            ("3", true)
        );
        // A window someone named after the session: its number too.
        let named = tree(
            r#"{"mux":"tmux","attached":true,"sessions":[{"id":"$0","name":"api"}],
                "windows":[{"id":"@1","session":"$0","index":1,"name":"api","paneCount":1}],
                "panes":[{"id":"%1","window":"@1","index":0,"command":"zsh","path":"/srv/web"}],
                "activeSession":"$0","activeWindow":"@1","activePane":"%1"}"#,
        );
        assert_eq!(crumbs(Some(named)).names("agent").project, "1");
        // They differ: today's names.
        let differ = tree(
            r#"{"mux":"herdr","attached":true,"sessions":[{"id":"wV","name":"moshpit"}],
                "windows":[{"id":"wV:t3","session":"wV","index":1,"name":"1","paneCount":1}],
                "panes":[{"id":"wV:p4","window":"wV:t3","index":0,"command":"claude",
                          "path":"/Users/dev/code/moshpit-site"}],
                "activeSession":"wV","activeWindow":"wV:t3","activePane":"wV:p4"}"#,
        );
        let names = crumbs(Some(differ)).names("agent");
        assert_eq!(
            (names.project.as_str(), names.project_numbered),
            ("moshpit-site", false)
        );
    }

    #[test]
    fn panels_read_their_phases() {
        let d: Dictation = serde_json::from_str(
            r#"{"phase":{"phase":"failed","message":"No mic","settings":true},"engine":"Apple · en-US"}"#,
        )
        .unwrap();
        assert_eq!(
            d.phase,
            DictationPhase::Failed {
                message: "No mic".into(),
                settings: true
            }
        );
        let a: Attachment =
            serde_json::from_str(r#"{"phase":{"phase":"uploading","fraction":0.5}}"#).unwrap();
        assert_eq!(a.phase, AttachmentPhase::Uploading { fraction: 0.5 });
        let p: Preview =
            serde_json::from_str(r#"{"phase":{"phase":"confirm","size":"80 MB"},"name":"a.mov"}"#)
                .unwrap();
        assert_eq!(
            p.phase,
            PreviewPhase::Confirm {
                size: "80 MB".into()
            }
        );
    }
}

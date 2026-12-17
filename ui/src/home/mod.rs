//! Home (`docs/nsh/UI-DESIGN.md` §6.1): the app's first screen, which says
//! at a glance which agent waits on you and takes you to it in one tap.
//!
//! Top to bottom, under the large-title bar ([`bar`], R4):
//!
//! - NEEDS YOU, across hosts, only while someone waits: one row per waiting
//!   agent, its host in its subtitle. Nobody waits: a quiet line of facts
//!   ("Nothing needs you · 2 working · 9 idle"), and nothing at all while
//!   no host is up.
//! - CONNECTIONS: a card per host with a session, in the order they were
//!   saved. Its head (the host's mark, name, transport, `user@host · 3h`,
//!   a "1 waiting" badge, ⋯) over what it has: its agents by state, the
//!   idle ones folded into one row, or other panes when no agents run on
//!   the host, plus the way to all its sessions (with multiple live hosts,
//!   cards without active agents fold to `home-card-expand-<connection>`);
//!   or one row saying it connects, is lost, failed, or stalled.
//! - SAVED: one card, a row per host that is not connected. When a quiet
//!   auto-connect fails and retires to SAVED, `quietFailure` adds a compact
//!   inline subtitle reason (and `home-saved-edit-<connection>` for address/port
//!   or credential issues).
//!
//! No version line, no tagline, no grid on a Home with hosts; the empty
//! Home keeps the grid and the app's mark (§10, decision 1).
//!
//! Every row is one target: an agent's opens the terminal on its pane, a
//! card's head opens (or connects, or reconnects) the host, ⋯ on the head
//! is the only second button. A row's secondary actions are the host's
//! long-press menus (by the row's identifier: `home-head-<connection>`,
//! `home-pane-<connection>-<pane>`) and the swipe tray: a head's or a saved
//! row's, a pane's most used ones (B499, [`swipe::pane_tray`]).
//!
//! The host owns the data and the navigation. It posts what Home shows
//! ([`Message`]): `{"op": "home", …}` ([`model::HomeState`]) whenever any
//! of it changes; the page derives what to draw ([`model`]: R5) and tells
//! the host what the user asks ([`Intent`]: `{"ev": "pane", …}`). The one
//! thing only the page knows is which hosts have their idle group open: it
//! tells the host each change (`{"ev": "tree", …, "idle": true}`) and gets
//! it back when it is made again (`{"op": "trees", …}`).

pub mod bar;
mod card;
pub mod model;
pub mod pet;
pub(crate) mod rows;
pub mod swipe;
pub mod talk;
pub mod words;

use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc, time::Duration};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum RadarFilter {
    #[default]
    Off,
    Active,
    Working,
    Done,
    Idle,
}

use nsh_core::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    channel::{self, Channel},
    nav_bar::BarMetrics,
    screen::Screen,
    theme,
    ui::{
        button::{Variant, button},
        empty::empty,
        feedback::separator,
        motion,
        notice::{BannerTone, banner},
        section::{Inset, SectionVariant, section},
        status::{Badge, BadgeVariant, Status, badge_with, share_breath, status_dot},
        tokens::{number, token},
        typography::{TextToken, eyebrow},
    },
};
pub use model::HomeState;
use model::{AgentCounts, AgentState, GlobalAgentRow};

/// A message from the host.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// `{"op": "home", …}`: what Home shows now.
    Home(Box<HomeState>),
    /// `{"op": "trees", "trees": […]}`: what the page last said of each
    /// host's lists, for a page made again.
    Trees(Vec<TreeState>),
    /// `{"op": "pet", …}`: the companion, and the count of its moments
    /// ([`pet`]).
    Pet(Box<moshpit_pet::PetView>, u64),
    /// `{"op": "visible", …}`: Home on screen or not, with the local hour
    /// and day ([`talk`]).
    Visible(talk::Visible),
    /// `{"op": "top"}`: scroll to the top, where "Needs you" lists every
    /// agent waiting (B661: the island's "+N more").
    Top,
    /// `{"op": "held", "shares": […]}`: the shares the host held back
    /// (B622), oldest first.
    Held(Vec<model::HeldShare>),
    /// `{"op": "consent", "consent": …}`: first-time agent notification
    /// consent prompt surfaced inline on the matching host card.
    Consent(Option<ConsentPrompt>),
}

/// First-time agent notification consent for one connected host, shown inline
/// on its Home card so users who connect in-place on Home never miss it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsentPrompt {
    pub connection: String,
    pub label: String,
    #[serde(default)]
    pub agents: Vec<String>,
}

/// What the page says of one host's lists: its idle group open or not;
/// and, for the sessions page (R7), the sessions collapsed and the windows
/// showing their panes.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeState {
    pub connection: String,
    #[serde(default)]
    pub collapsed: Vec<String>,
    #[serde(default)]
    pub expanded: Vec<String>,
    /// Home's idle group is open on this host's card.
    #[serde(default)]
    pub idle: bool,
    /// The sessions page has told this host's sessions and windows (an
    /// event carrying `collapsed` or `expanded`). A tree Home's idle group
    /// alone made is not a disclosure the page kept: past eight sessions,
    /// it read as "nothing folded" and opened them all (B553).
    #[serde(default)]
    pub told: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TreesFields {
    trees: Vec<TreeState>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HeldFields {
    shares: Vec<model::HeldShare>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConsentFields {
    consent: Option<ConsentPrompt>,
}

impl Message {
    /// The message of `json`, or why it is not one.
    pub fn parse(json: &str) -> Result<Message, String> {
        let (op, fields) = channel::split_op("home", json)?;
        let fields = serde_json::Value::Object(fields);
        match op.as_str() {
            "home" => serde_json::from_value(fields)
                .map(|state| Message::Home(Box::new(state)))
                .map_err(|e| format!("home: home: {e}")),
            "trees" => serde_json::from_value::<TreesFields>(fields)
                .map(|f| Message::Trees(f.trees))
                .map_err(|e| format!("home: trees: {e}")),
            "pet" => pet::parse(fields).map(|(view, seq)| Message::Pet(Box::new(view), seq)),
            "visible" => serde_json::from_value(fields)
                .map(Message::Visible)
                .map_err(|e| format!("home: visible: {e}")),
            "top" => Ok(Message::Top),
            "held" => serde_json::from_value::<HeldFields>(fields)
                .map(|f| Message::Held(f.shares))
                .map_err(|e| format!("home: held: {e}")),
            "consent" => serde_json::from_value::<ConsentFields>(fields)
                .map(|f| Message::Consent(f.consent))
                .map_err(|e| format!("home: consent: {e}")),
            other => Err(format!("home: no op {other:?}")),
        }
    }

    /// The JSON a host posts for it.
    pub fn to_json(&self) -> String {
        match self {
            Message::Home(state) => {
                let mut value = serde_json::to_value(state).expect("a state serializes");
                value["op"] = json!("home");
                value.to_string()
            }
            Message::Trees(trees) => json!({"op": "trees", "trees": trees}).to_string(),
            Message::Pet(view, seq) => {
                let mut value = serde_json::to_value(view).expect("a pet serializes");
                value["op"] = json!("pet");
                value["seq"] = json!(seq);
                value.to_string()
            }
            Message::Visible(visible) => {
                let mut value = serde_json::to_value(visible).expect("a visible serializes");
                value["op"] = json!("visible");
                value.to_string()
            }
            Message::Top => json!({"op": "top"}).to_string(),
            Message::Held(shares) => json!({"op": "held", "shares": shares}).to_string(),
            Message::Consent(consent) => json!({"op": "consent", "consent": consent}).to_string(),
        }
    }
}

/// What the user asks the host for (`{"ev": …}`), each naming the
/// connection it is about (by id) and, for a pane, the pane. The session,
/// window and pane actions past [`Intent::Sessions`] are the long-press
/// menus' and the sessions page's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    /// The bar's Settings.
    Settings,
    /// The bar's +, or the empty state's Add connection.
    Add,
    /// The iPad sidebar's button: hide or show the sidebar.
    ToggleSidebar,
    /// Connect a saved host (its row), or one whose session is gone (its
    /// head, Reconnect).
    Connect(String),
    /// Open the terminal where it was: a live head, Open terminal.
    Enter(String),
    /// Open the terminal on a window (`selectWindow`).
    Window {
        connection: String,
        window: String,
    },
    /// Open the terminal on a pane (`selectPane`): an agent's row, another
    /// pane's.
    Pane {
        connection: String,
        pane: String,
    },
    /// All of a host's sessions or workspaces (§6.2: the sessions page).
    Sessions(String),
    /// A stalled attach: tear down and connect afresh.
    RetryAttach(String),
    /// Disconnect (⋯, the head's swipe and long press).
    Disconnect(String),
    /// Read the host's sessions again.
    Refresh(String),
    /// Name a new session.
    NewSession(String),
    /// A new agent task (herdr).
    NewAgentTask(String),
    /// Restart herdr's server over a version skew.
    RestartServer(String),
    /// Edit the connection.
    Edit(String),
    /// Delete the connection (the host asks first).
    Delete(String),
    /// The "Jump hosts (N)" row: the list of jump-host-only connections.
    JumpHosts,
    RenameSession {
        connection: String,
        session: String,
    },
    KillSession {
        connection: String,
        session: String,
    },
    NewWindow {
        connection: String,
        session: String,
    },
    RemoveWorktree {
        connection: String,
        session: String,
    },
    RenameWindow {
        connection: String,
        window: String,
    },
    KillWindow {
        connection: String,
        window: String,
    },
    NewPane {
        connection: String,
        window: String,
    },
    KillPane {
        connection: String,
        pane: String,
    },
    /// Send a held share to another pane (B622): the host offers its panes.
    SendShare {
        connection: String,
        share: String,
    },
    /// Discard a held share.
    DiscardShare {
        connection: String,
        share: String,
    },
    /// Open Host Setup for a live host straight from Home.
    HostSetup(String),
    /// Escape hatch for a stalled tmux attach: open a plain shell without
    /// changing the connection's saved multiplexer.
    OpenPlainShell(String),
    /// Clear a failed/dead card back to SAVED on explicit user request.
    DismissDead(String),
    /// Open iOS Settings (e.g. for Local Network permission on a LAN failure).
    OpenIosSettings,
    /// Pull-to-refresh on Home: refresh all live connections' trees.
    RefreshAll,
    /// Inline HostCare consent on a Home card: enable, defer, or decline.
    ConsentGrant(String),
    ConsentDismiss(String),
    ConsentDecline(String),
}

impl Intent {
    /// The event that tells the host.
    pub fn event(&self) -> serde_json::Value {
        let on = |ev: &str, connection: &str| json!({"ev": ev, "connection": connection});
        let at = |ev: &str, connection: &str, level: &str, id: &str| json!({"ev": ev, "connection": connection, level: id});
        match self {
            Intent::Settings => json!({"ev": "settings"}),
            Intent::Add => json!({"ev": "add"}),
            Intent::ToggleSidebar => json!({"ev": "toggle-sidebar"}),
            Intent::Connect(c) => on("connect", c),
            Intent::Enter(c) => on("enter", c),
            Intent::Window { connection, window } => at("window", connection, "window", window),
            Intent::Pane { connection, pane } => at("pane", connection, "pane", pane),
            Intent::Sessions(c) => on("sessions", c),
            Intent::RetryAttach(c) => on("retry-attach", c),
            Intent::Disconnect(c) => on("disconnect", c),
            Intent::Refresh(c) => on("refresh", c),
            Intent::NewSession(c) => on("new-session", c),
            Intent::NewAgentTask(c) => on("new-agent-task", c),
            Intent::RestartServer(c) => on("restart-server", c),
            Intent::Edit(c) => on("edit", c),
            Intent::Delete(c) => on("delete", c),
            Intent::JumpHosts => json!({"ev": "jump-hosts"}),
            Intent::RenameSession {
                connection,
                session,
            } => at("rename-session", connection, "session", session),
            Intent::KillSession {
                connection,
                session,
            } => at("kill-session", connection, "session", session),
            Intent::NewWindow {
                connection,
                session,
            } => at("new-window", connection, "session", session),
            Intent::RemoveWorktree {
                connection,
                session,
            } => at("remove-worktree", connection, "session", session),
            Intent::RenameWindow { connection, window } => {
                at("rename-window", connection, "window", window)
            }
            Intent::KillWindow { connection, window } => {
                at("kill-window", connection, "window", window)
            }
            Intent::NewPane { connection, window } => at("new-pane", connection, "window", window),
            Intent::KillPane { connection, pane } => at("kill-pane", connection, "pane", pane),
            Intent::SendShare { connection, share } => at("share-send", connection, "share", share),
            Intent::DiscardShare { connection, share } => {
                at("share-discard", connection, "share", share)
            }
            Intent::HostSetup(c) => on("host-setup", c),
            Intent::OpenPlainShell(c) => on("open-plain-shell", c),
            Intent::DismissDead(c) => on("dismiss-dead", c),
            Intent::OpenIosSettings => json!({"ev": "open-ios-settings"}),
            Intent::RefreshAll => json!({"ev": "refresh-all"}),
            Intent::ConsentGrant(c) => on("consent-grant", c),
            Intent::ConsentDismiss(c) => on("consent-dismiss", c),
            Intent::ConsentDecline(c) => on("consent-decline", c),
        }
    }
}

/// The page's props: the surface whose channel it talks through.
#[derive(Clone, PartialEq, Props)]
pub struct ScreenProps {
    /// The surface's id ([`Channel::find`]).
    pub surface: Prop<u64>,
}

/// What tells the host.
pub(crate) type Tell = Rc<dyn Fn(serde_json::Value)>;

/// What the rows of the page share: the host, what the page says of each
/// host's lists, the clock their durations read, the open swipe tray.
#[derive(Clone)]
pub(crate) struct Ctx {
    tell: Tell,
    /// By connection: what the page last said of its lists.
    trees: Signal<HashMap<String, TreeState>>,
    /// Per-session manual expand/collapse overrides for host cards.
    cards: Signal<HashMap<String, bool>>,
    /// Number of currently connected hosts carrying a multiplexer.
    live_count: Memo<usize>,
    /// Unix seconds, ticking every half minute.
    pub(crate) now: Signal<f64>,
    /// The row whose swipe tray is open (one at a time on the page).
    pub(crate) open: Signal<Option<String>>,
    /// The companion ([`pet`]).
    pub(crate) pet: pet::PetCtx,
    /// Where it perches and how, from what Home shows.
    pub(crate) perch: Memo<Option<(pet::Perch, moshpit_pet::Pose)>>,
    /// Hosts' marks are their pixel creatures ([`pet::creatures`]).
    pub(crate) creatures: Memo<bool>,
    /// Counts the host's `{"op": "top"}`: the list scrolls to its top.
    pub(crate) to_top: Signal<u64>,
    /// First-time HostCare agent notification consent waiting for a host.
    pub(crate) consent: Signal<Option<ConsentPrompt>>,
}

impl Ctx {
    /// Tells the host `intent`.
    pub(crate) fn ask(&self, intent: Intent) {
        (self.tell)(intent.event());
    }

    /// What tells the host (a swipe tray's actions: [`swipe::tray_row`]).
    pub(crate) fn teller(&self) -> Tell {
        self.tell.clone()
    }

    /// What `intent` asks, as a press handler.
    pub(crate) fn asking(&self, intent: Intent) -> impl Fn() + 'static {
        let tell = self.tell.clone();
        move || tell(intent.event())
    }

    /// Whether connection `id`'s idle group is open (tracked).
    pub(crate) fn idle_open(&self, id: &str) -> bool {
        self.trees
            .with(|trees| trees.get(id).is_some_and(|t| t.idle))
    }

    /// Opens or closes connection `id`'s idle group, its rows coming and
    /// going with the card's scoped layout animation, and tells the host.
    pub(crate) fn toggle_idle(&self, id: &str) {
        let mut next = self
            .trees
            .with_untracked(|trees| trees.get(id).cloned())
            .unwrap_or_else(|| TreeState {
                connection: id.to_owned(),
                ..TreeState::default()
            });
        next.idle = !next.idle;
        // Only what Home keeps: the sessions page (R7) sends the sessions
        // and windows it opens for the same host, and the host updates the
        // fields a page sends.
        (self.tell)(json!({
            "ev": "tree",
            "connection": id,
            "idle": next.idle,
        }));
        let id = id.to_owned();
        self.trees.update(move |trees| {
            trees.insert(id, next);
        });
    }

    /// Whether host card `connection` should show its full body vs a compact single-row summary.
    pub(crate) fn card_expanded(&self, connection: &model::Connection, fallback: &str) -> bool {
        let live_hosts = self.live_count.get();
        if let Some(open) = self.cards.with(|cards| cards.get(&connection.id).copied()) {
            return open;
        }
        model::has_active_agents(connection, fallback) || live_hosts <= 1
    }

    /// Toggles a host card's in-session manual expansion state.
    pub(crate) fn toggle_card(&self, id: &str, currently_open: bool) {
        let id = id.to_owned();
        self.cards.update(move |cards| {
            cards.insert(id, !currently_open);
        });
    }
}

/// Animates only the frames moved by `target`'s size/structure change (no
/// whole-surface create/delete fade blink); nothing with reduced motion.
pub(crate) fn animate_region(target: &ElementRef) {
    if reduce_motion() {
        return;
    }
    target.animate_layout(nsh_core::LayoutTransition::new(
        nsh_core::LayoutCurve::EaseInEaseOut,
        motion::Duration::Base.ms(),
    ));
}

/// The agent name a pane falls back to when its hook names none and its
/// program is no agent Home knows ("agent").
pub(crate) fn agent_word() -> String {
    t!("agent")
}

/// The pet's talk (§17): Home's changes, its milestones and its
/// visibility, turned into cues for its chatter.
fn talk_on(state: Signal<Option<HomeState>>, pet: &pet::PetCtx) {
    // The perched agent's and its host's edges.
    {
        let pet = pet.clone();
        let edges = std::rc::Rc::new(std::cell::RefCell::new(talk::Edges::default()));
        effect(move || {
            let cue = state.with(|s| {
                let s = s.as_ref()?;
                edges
                    .borrow_mut()
                    .next(&s.connections, &agent_word(), unix_now())
            });
            if let Some((cue, fill)) = cue {
                untracked(|| pet.cue(cue, fill, unix_now()));
            }
        });
    }
    // Its milestones.
    {
        let pet = pet.clone();
        let milestones = std::rc::Rc::new(std::cell::RefCell::new(talk::Milestones::default()));
        effect(move || {
            let seq = pet.seq.get();
            let cue = pet.view.with(|v| {
                v.as_ref()
                    .and_then(|v| milestones.borrow_mut().next(v, seq))
            });
            if let Some(cue) = cue {
                untracked(|| pet.cue(cue, talk::Fill::default(), unix_now()));
            }
        });
    }
    // Home on screen: the chatter knows; once it has settled, a kept
    // milestone or the night's or the morning's line.
    {
        let pet = pet.clone();
        effect(move || {
            let visible = pet.visible.get().visible;
            pet.chatter.borrow_mut().visible(visible, unix_now());
            if visible {
                let pet = pet.clone();
                let settle = Duration::from_secs_f64(moshpit_pet::talk::SETTLE_SECS);
                drop(set_timeout(settle, move || pet.arrived(unix_now())));
            }
        });
    }
}

/// Home.
#[component]
pub fn HomeScreen(props: ScreenProps) -> impl IntoElement {
    let channel = Channel::find(props.surface.get_untracked());
    // Home is a root, never in a sheet: its inline row is the platform's
    // standard bar.
    let bar = BarMetrics::standard(idiom());
    let state = signal(None::<HomeState>);
    let held = signal(Vec::<model::HeldShare>::new());
    let consent = signal(None::<ConsentPrompt>);
    let trees = signal(HashMap::<String, TreeState>::new());
    let pet_ctx = pet::PetCtx::new();
    let (pet_view, pet_seq, pet_visible) = (pet_ctx.view, pet_ctx.seq, pet_ctx.visible);
    let to_top = signal(0u64);
    let filter = signal(RadarFilter::Off);
    channel::hear(
        channel.as_ref(),
        Screen::Home,
        Message::parse,
        move |message| match message {
            Message::Home(next) => state.set(Some(*next)),
            Message::Trees(next) => trees.set(
                next.into_iter()
                    .map(|t| (t.connection.clone(), t))
                    .collect(),
            ),
            Message::Pet(view, seq) => {
                pet_view.set(Some(*view));
                pet_seq.set(seq);
            }
            Message::Visible(visible) => pet_visible.set(visible),
            Message::Top => to_top.update(|n| *n += 1),
            Message::Held(shares) => held.set(shares),
            Message::Consent(next) => consent.set(next),
        },
    );
    talk_on(state, &pet_ctx);
    // One breath for every working dot on the page (§4.12).
    share_breath();
    let now = signal(unix_now());
    let _ticker = set_interval(Duration::from_secs(30), move || now.set(unix_now()));
    let perch = {
        let pet = pet_ctx.clone();
        computed(move || {
            let home = pet.home();
            state.with(|s| {
                s.as_ref()
                    .and_then(|s| pet::perch(&s.connections, &agent_word(), home.as_ref()))
            })
        })
    };
    let creatures = computed(move || pet_view.with(|v| pet::creatures(v.as_ref())));
    let live_count = computed(move || {
        state.with(|s| {
            s.as_ref().map_or(0, |s| {
                s.connections
                    .iter()
                    .filter(|c| c.link == model::Link::Live && c.control.is_some())
                    .count()
            })
        })
    });
    let ctx = Ctx {
        tell: tell_host(channel),
        trees,
        cards: signal(HashMap::new()),
        live_count,
        now,
        open: signal(None),
        pet: pet_ctx,
        perch,
        creatures,
        to_top,
        consent,
    };
    let _seen = pet::seen(ctx.tell.clone());
    let offset = animated_value(0.0);
    let pull = animated_value(0.0);
    let ready = computed(move || state.with(Option::is_some));
    let empty = computed(move || {
        state.with(|s| {
            s.as_ref()
                .is_some_and(|s| s.connections.is_empty() && s.jump_hosts == 0)
        })
    });
    let list = {
        let ctx = ctx.clone();
        move || list(state, held, bar, ctx.clone(), filter, offset, pull)
    };
    let trailing = vec![
        bar::BarButton {
            symbol: "gearshape",
            label: t!("Settings"),
            test_id: "home-settings",
            on_press: Rc::new(ctx.asking(Intent::Settings)),
        },
        bar::BarButton {
            symbol: "plus",
            label: t!("Add Connection"),
            test_id: "home-add",
            on_press: Rc::new(ctx.asking(Intent::Add)),
        },
    ];
    let add: Rc<dyn Fn()> = Rc::new(ctx.asking(Intent::Add));
    let alone = ctx.clone();
    let toggle: Rc<dyn Fn()> = Rc::new(ctx.asking(Intent::ToggleSidebar));
    let tell = ctx.tell.clone();
    view()
        .flex_1()
        .relative()
        .bg(move || token("background"))
        .test_id("home")
        .child(crate::boundary::ready_body(
            move || ready.get() && !empty.get(),
            list,
            tell.clone(),
        ))
        .child(crate::boundary::ready_body(
            move || empty.get(),
            move || empty_page(bar, add.clone(), alone.clone()),
            tell,
        ))
        .child({
            let sidebar = computed(move || state.with(|s| s.as_ref().is_some_and(|s| s.sidebar)));
            dynamic(move || {
                let sidebar = sidebar.get();
                let (trailing, toggle) = (trailing.clone(), toggle.clone());
                untracked(move || {
                    let leading = sidebar.then(|| bar::BarButton {
                        symbol: "sidebar.left",
                        label: t!("Hide Sidebar"),
                        test_id: "home-sidebar",
                        on_press: toggle,
                    });
                    bar::bar(bar, t!("Moshpit"), leading, trailing, offset, pull)
                })
            })
        })
}

/// The time now, in Unix seconds, on the engine's clock: the system's on a
/// device, the one a headless test sets in a test.
fn unix_now() -> f64 {
    nsh_core::time::unix_ms() / 1000.0
}

/// What tells the host `event` (`{"ev": …}`), if the page has a channel.
fn tell_host(channel: Option<Arc<Channel>>) -> Tell {
    Rc::new(move |event| {
        if let Some(channel) = &channel {
            channel.tell(&event);
        }
    })
}

/// From the large title to the first group, and between groups (§6.1
/// structure 1, §3.2: `space-6`).
pub(crate) const FIRST_GAP: f32 = 8.0;
pub(crate) const GROUP_GAP: f32 = 24.0;
/// Under the last group, above the bottom's safe area.
const BOTTOM: f32 = 32.0;

/// The page's margin: where the cards' edge and the large title are.
pub(crate) fn margin() -> f32 {
    number("space-page")
}

/// The list: the top group (NEEDS YOU or the summary), CONNECTIONS, SAVED,
/// under the bar's large title; at most `content-max-width` wide, centered.
fn list(
    state: Signal<Option<HomeState>>,
    held: Signal<Vec<model::HeldShare>>,
    bar: BarMetrics,
    ctx: Ctx,
    filter: Signal<RadarFilter>,
    offset: AnimatedValue,
    pull: AnimatedValue,
) -> AnyElement {
    let connections = computed(move || {
        state.with(|s| {
            s.as_ref()
                .map(|s| s.connections.clone())
                .unwrap_or_default()
        })
    });
    let summary = computed(move || connections.with(|c| model::summary(c, &agent_word())));
    let counts = computed(move || connections.with(|c| model::agent_counts(c, &agent_word())));
    let global_agents = computed(move || connections.with(|c| model::all_agents(c, &agent_word())));
    let waiting = computed(move || {
        connections.with(|c| {
            model::needs_you(c, &agent_word())
                .into_iter()
                .map(|w| {
                    // The login, for the path's `~`.
                    let host = c.iter().find(|c| c.id == w.row.connection);
                    let user = host.map(|c| c.user.clone()).unwrap_or_default();
                    // Its swipe tray, as on its host's card (B499).
                    let tray = host
                        .map(|c| rows::pane_tray_of(c, &w.row.pane))
                        .unwrap_or_default();
                    (w, user, tray)
                })
                .collect::<Vec<_>>()
        })
    });
    let hosts = computed(move || {
        connections.with(|c| {
            c.iter()
                .filter(|c| c.link != model::Link::Saved)
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    let saved = computed(move || {
        connections.with(|c| {
            c.iter()
                .filter(|c| c.link == model::Link::Saved)
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    // What shows, in order, so each group knows whether one is above it.
    let has_held = computed(move || held.with(|h| !h.is_empty()));
    let top = computed(move || summary.get() != model::Summary::Nothing);
    let has_hosts = computed(move || hosts.with(|h| !h.is_empty()));
    let has_saved = computed(move || saved.with(|s| !s.is_empty()));
    let jump_count = computed(move || state.with(|s| s.as_ref().map_or(0, |s| s.jump_hosts)));
    let gap = |above: bool| px(if above { GROUP_GAP } else { FIRST_GAP });

    let scroller = element_ref();
    // The pet asks about the app icon (B668), once its hatch has played,
    // strictly below NEEDS YOU and only while nothing urgent needs attention.
    let offers_icon = {
        let pet = ctx.pet.clone();
        computed(move || {
            pet::offers_icon(&pet) && !matches!(summary.get(), model::Summary::NeedsYou { .. })
        })
    };
    let refreshing = computed(move || {
        connections.with(|c| {
            c.iter()
                .any(|c| c.control.as_ref().is_some_and(|ctrl| ctrl.refreshing))
        })
    });
    let content = view()
        .w_full()
        .px(move || px(margin()))
        .child(view().h(move || bar::space(bar)))
        .child(when(move || has_held.get(), {
            let ctx = ctx.clone();
            move || {
                view()
                    .w_full()
                    .mt(px(FIRST_GAP))
                    .child(held_group(held, ctx.clone()))
            }
        }))
        .child(when(move || top.get(), {
            let ctx = ctx.clone();
            move || {
                view()
                    .w_full()
                    .mt(move || gap(has_held.get()))
                    .z_index(pet::over(&ctx, |p| *p == pet::Perch::NeedsYou))
                    .child(top_group(
                        summary,
                        waiting,
                        counts,
                        global_agents,
                        connections,
                        filter,
                        ctx.clone(),
                    ))
            }
        }))
        .child(when(move || offers_icon.get(), {
            let ctx = ctx.clone();
            move || {
                view()
                    .w_full()
                    .mt(move || gap(has_held.get() || top.get()))
                    .child(pet::icon_offer(ctx.clone()))
            }
        }))
        .child(when(move || has_hosts.get(), {
            let ctx = ctx.clone();
            move || {
                view()
                    .w_full()
                    .mt(move || gap(has_held.get() || top.get() || offers_icon.get()))
                    .z_index(pet::over(&ctx, |p| matches!(p, pet::Perch::Host(_))))
                    .child(connections_group(hosts, ctx.clone()))
            }
        }))
        .child(when(move || has_saved.get(), {
            let ctx = ctx.clone();
            move || {
                view()
                    .w_full()
                    .mt(move || {
                        gap(has_held.get() || top.get() || offers_icon.get() || has_hosts.get())
                    })
                    .z_index(pet::over(&ctx, |p| *p == pet::Perch::Saved))
                    .child(saved_group(saved, ctx.clone()))
            }
        }))
        .child(when(move || jump_count.get() > 0, {
            let ctx = ctx.clone();
            move || {
                view()
                    .w_full()
                    .mt(move || {
                        gap(has_held.get()
                            || top.get()
                            || offers_icon.get()
                            || has_hosts.get()
                            || has_saved.get())
                    })
                    .child(rows::jump_hosts_card(jump_count, &ctx))
            }
        }))
        .child(view().h(move || px(BOTTOM + safe_area().bottom.0)));
    let on_refresh = {
        let ctx = ctx.clone();
        move |_: &()| ctx.ask(Intent::RefreshAll)
    };
    let scroll = scroll()
        .w_full()
        .h_full()
        .max_w(px(number("content-max-width")))
        .test_id("home-list")
        .scroll_value(&offset)
        .pull_value(&pull)
        .refreshing(move || refreshing.get())
        .on_refresh(on_refresh)
        .element_ref(&scroller)
        // UI-DESIGN §4.18 (c): let go part way through the large title's
        // collapse, the list settles at the nearer end; at once with
        // reduced motion.
        .on_scroll_end(move |at: &Point<Points>| {
            if let Some(y) = bar::LargeTitleMotion::now().settle(at.y.0) {
                scroller.scroll_to(point(px(0.0), px(y)), !reduce_motion());
            }
        })
        .child(content);
    // The host's "to the top" (B661): where "Needs you" is.
    {
        let to_top = ctx.to_top;
        effect(move || {
            if to_top.get() > 0 {
                scroller.scroll_to(point(px(0.0), px(0.0)), !reduce_motion());
            }
        });
    }
    view()
        .absolute()
        .inset_0()
        .items_center()
        .child(scroll)
        .into_element()
}

/// The shares the host held back (B622), above the rest of the page: a
/// quiet notice each (a banner, §4.16), saying what happened, with Send
/// to… and a close that discards the share.
fn held_group(held: Signal<Vec<model::HeldShare>>, ctx: Ctx) -> AnyElement {
    view()
        .w_full()
        .gap(px(8.0))
        .test_id("home-held")
        .child(each(
            held,
            |share: &model::HeldShare| share.id.clone(),
            move |share, _| {
                let (id, connection) =
                    share.with_untracked(|s| (s.id.clone(), s.connection.clone()));
                banner(BannerTone::Info, move || {
                    share.with(|s| held_words(s).into())
                })
                .icon("photo")
                .action(
                    t!("Send to…"),
                    ctx.asking(Intent::SendShare {
                        connection: connection.clone(),
                        share: id.clone(),
                    }),
                )
                .action_test_id(&format!("home-held-send-{id}"))
                .on_close(ctx.asking(Intent::DiscardShare {
                    connection,
                    share: id.clone(),
                }))
                .close_label(t!("Discard"))
                .close_test_id(&format!("home-held-discard-{id}"))
                .test_id(&format!("home-held-{id}"))
                .into_element()
            },
        ))
        .into_element()
}

/// What a held share's notice says: that it wasn't delivered, and why.
pub(crate) fn held_words(share: &model::HeldShare) -> String {
    match share.reason {
        model::HeldReason::PaneGone => t!("A share wasn't delivered: that pane is closed."),
        model::HeldReason::AgentExited | model::HeldReason::AnotherProgram => t!(
            "A share wasn't delivered: that pane isn't running %@ any more.",
            arg1 = share.agent.clone()
        ),
    }
    .to_string()
}

/// The top group: NEEDS YOU while someone waits, interactive Agent Radar +
/// status filter pills whenever agents run, else the connection summary line.
fn top_group(
    summary: Memo<model::Summary>,
    waiting: Memo<Vec<(model::WaitingRow, String, Vec<swipe::Action>)>>,
    counts: Memo<AgentCounts>,
    global_agents: Memo<Vec<GlobalAgentRow>>,
    connections: Memo<Vec<model::Connection>>,
    filter: Signal<RadarFilter>,
    ctx: Ctx,
) -> AnyElement {
    let top_ref = element_ref();
    let needs = computed(move || matches!(summary.get(), model::Summary::NeedsYou { .. }));
    let has_agents = computed(move || counts.get().total() > 0);
    // NEEDS YOU's arrival or departure shifts what sits below smoothly.
    let first_needs = Cell::new(true);
    effect(move || {
        needs.with(|_| ());
        if !first_needs.replace(false) {
            animate_region(&top_ref);
        }
    });
    let body = dynamic(move || {
        let ctx = ctx.clone();
        if has_agents.get() {
            let show_needs = needs.get();
            untracked(move || {
                let mut group = view().w_full().gap(px(14.0));
                if show_needs {
                    group = group.child(needs_you(waiting, &top_ref, ctx.clone()));
                }
                group
                    .child(agent_filter_bar(counts, filter, &top_ref))
                    .child(agent_radar(global_agents, connections, filter, ctx))
                    .into_element()
            })
        } else {
            untracked(move || summary_line(summary))
        }
    });
    view()
        .w_full()
        .element_ref(&top_ref)
        .child(body)
        .into_element()
}

fn filter_pill(
    label: impl Fn() -> SharedString + 'static,
    dot: Option<Status>,
    active: impl Fn() -> bool + Copy + 'static,
    on_press: impl Fn() + 'static,
    test_id: &str,
) -> AnyElement {
    let label: Rc<dyn Fn() -> SharedString> = Rc::new(label);
    let text_label = label.clone();
    let a11y_label = label;
    let mut inner = view()
        .min_h(px(30.0))
        .py(px(5.0))
        .px(px(12.0))
        .rounded_full()
        .border_curve(BorderCurve::Continuous)
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .bg(move || {
            token(if active() {
                "primary-soft"
            } else {
                "surface-recessed"
            })
        })
        .border(px(0.5))
        .border_color(move || token(if active() { "primary-border" } else { "border" }));
    if let Some(status) = dot {
        inner = inner.child(status_dot(status));
    }
    inner = inner.child(
        TextToken::Footnote
            .apply(text(move || text_label()))
            .number_of_lines(1u32)
            .tabular_nums()
            .text_color(move || {
                token(if active() {
                    "primary-text"
                } else {
                    "muted-foreground"
                })
            }),
    );
    view()
        .min_h(px(30.0))
        .min_w(px(44.0))
        .hit_slop(EdgeInsets {
            top: Points(7.0),
            right: Points(2.0),
            bottom: Points(7.0),
            left: Points(2.0),
        })
        .role(AccessibilityRole::Button)
        .label(move || a11y_label())
        .accessibility_state(move || AccessibilityState {
            selected: active(),
            ..AccessibilityState::default()
        })
        .active(|s| s.opacity(0.65))
        .on_press(on_press)
        .test_id(test_id)
        .child(inner)
        .into_element()
}

/// Interactive cross-host state filter pills above the Global Agent Radar,
/// keeping fixed slots so count changes update text in place without rebuild.
fn agent_filter_bar(
    counts: Memo<AgentCounts>,
    filter: Signal<RadarFilter>,
    top_ref: &ElementRef,
) -> AnyElement {
    let show_bar = computed(move || counts.with(|c| c.working + c.done + c.idle > 0));
    let has_active = computed(move || counts.with(|c| c.working + c.done > 0));
    let has_working = computed(move || counts.with(|c| c.working > 0));
    let has_done = computed(move || counts.with(|c| c.done > 0));
    let has_idle = computed(move || counts.with(|c| c.idle > 0));
    let top_ref = *top_ref;
    when(
        move || show_bar.get(),
        move || {
            let toggle = move |target: RadarFilter| {
                animate_region(&top_ref);
                if filter.get_untracked() == target {
                    filter.set(RadarFilter::Off);
                } else {
                    filter.set(target);
                }
            };
            view()
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .test_id("home-agent-filter")
                .child(when(
                    move || has_active.get(),
                    move || {
                        filter_pill(
                            move || {
                                format!("{} {}", t!("Active"), counts.with(|c| c.working + c.done))
                                    .into()
                            },
                            None,
                            move || filter.get() == RadarFilter::Active,
                            move || toggle(RadarFilter::Active),
                            "home-filter-all",
                        )
                    },
                ))
                .child(when(
                    move || has_working.get(),
                    move || {
                        filter_pill(
                            move || t!("%lld working", arg1 = counts.with(|c| c.working)).into(),
                            Some(Status::Working),
                            move || filter.get() == RadarFilter::Working,
                            move || toggle(RadarFilter::Working),
                            "home-filter-working",
                        )
                    },
                ))
                .child(when(
                    move || has_done.get(),
                    move || {
                        filter_pill(
                            move || {
                                crate::plural!("%lld done", counts.with(|c| c.done as i64)).into()
                            },
                            Some(Status::Done),
                            move || filter.get() == RadarFilter::Done,
                            move || toggle(RadarFilter::Done),
                            "home-filter-done",
                        )
                    },
                ))
                .child(when(
                    move || has_idle.get(),
                    move || {
                        filter_pill(
                            move || {
                                crate::plural!("%lld idle", counts.with(|c| c.idle as i64)).into()
                            },
                            Some(Status::Idle),
                            move || filter.get() == RadarFilter::Idle,
                            move || toggle(RadarFilter::Idle),
                            "home-filter-idle",
                        )
                    },
                ))
        },
    )
    .into_element()
}

/// Cross-host Global Agent Radar card matching the current filter pill.
fn agent_radar(
    global_agents: Memo<Vec<GlobalAgentRow>>,
    connections: Memo<Vec<model::Connection>>,
    filter: Signal<RadarFilter>,
    ctx: Ctx,
) -> AnyElement {
    let radar_items = computed(move || {
        let selected = filter.get();
        if selected == RadarFilter::Off {
            return Vec::new();
        }
        let all = global_agents.get();
        let filter_state = |target: AgentState| -> Vec<GlobalAgentRow> {
            all.iter()
                .filter(|item| item.row.state == target)
                .cloned()
                .collect()
        };
        let shown: Vec<GlobalAgentRow> = match selected {
            RadarFilter::Off => Vec::new(),
            RadarFilter::Working => filter_state(AgentState::Working),
            RadarFilter::Done => filter_state(AgentState::Done),
            RadarFilter::Idle => filter_state(AgentState::Idle),
            RadarFilter::Active => {
                let mut active = filter_state(AgentState::Working);
                active.extend(filter_state(AgentState::Done).into_iter().take(5));
                active
            }
        };
        connections.with(|conns| {
            shown
                .into_iter()
                .map(|item| {
                    let tray = conns
                        .iter()
                        .find(|c| c.id == item.row.connection)
                        .map(|c| rows::pane_tray_of(c, &item.row.pane))
                        .unwrap_or_default();
                    (item, tray)
                })
                .collect::<Vec<_>>()
        })
    });
    let has_radar = computed(move || radar_items.with(|items| !items.is_empty()));
    let radar_count = computed(move || radar_items.with(Vec::len));
    when(
        move || has_radar.get(),
        move || {
            let ctx = ctx.clone();
            view()
                .w_full()
                .gap(px(8.0))
                .test_id("home-agent-radar")
                .child(group_header(
                    t!("Agents"),
                    Some(
                        badge_with(move || radar_count.get().to_string().into())
                            .variant(BadgeVariant::Neutral)
                            .test_id("home-agent-radar-count"),
                    ),
                ))
                .child(section().item(
                    each(
                        radar_items,
                        |(item, _)| (item.row.connection.clone(), item.row.pane.clone()),
                        move |item, index| {
                            let sep =
                                when(move || index.get() > 0, || separator(Inset::Lead.points()))
                                    .into_element();
                            let row_el = rows::reactive_radar_row(item, &ctx).into_element();
                            vec![sep, row_el]
                        },
                    ),
                    Inset::Lead,
                ))
        },
    )
    .into_element()
}

/// A group's title (an eyebrow: a heading to screen readers) with a badge
/// beside it, on the cards' text line (32 pt in: the page's margin and the
/// card's padding).
fn group_header(title: String, badge: Option<Badge>) -> AnyElement {
    // The badge goes under the title when the two don't fit, and the title
    // wraps when it alone doesn't (B838): at AX5 German's "WARTET AUF
    // DICH" pushed NEEDS YOU's count off the screen (to x 425 of 402).
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .ps(px(crate::ui::row::PADDING_X))
        .min_h(px(20.0))
        .child(
            eyebrow(text(title))
                .role(AccessibilityRole::Header)
                .flex_shrink(1.0)
                .min_w(px(0.0)),
        )
        .children(badge)
        .into_element()
}

/// NEEDS YOU: its title and count, then a card with a row per waiting
/// agent, the one waiting longest first (R5's order), updating rows in place.
fn needs_you(
    waiting: Memo<Vec<(model::WaitingRow, String, Vec<swipe::Action>)>>,
    top_ref: &ElementRef,
    ctx: Ctx,
) -> AnyElement {
    let count = computed(move || waiting.with(Vec::len));
    let who = computed(move || {
        waiting.with(|w| {
            w.iter()
                .map(|(w, _, _)| (w.row.connection.clone(), w.row.pane.clone()))
                .collect::<Vec<_>>()
        })
    });
    let first_who = Cell::new(true);
    {
        let top_ref = *top_ref;
        effect(move || {
            who.with(|_| ());
            if !first_who.replace(false) {
                animate_region(&top_ref);
            }
        });
    }
    let list_ctx = ctx.clone();
    let card = section()
        .variant(SectionVariant::Attention)
        .item(
            each(
                waiting,
                |(w, _, _)| (w.row.connection.clone(), w.row.pane.clone()),
                move |item, index| {
                    let sep = when(move || index.get() > 0, || separator(Inset::Lead.points()))
                        .into_element();
                    let row_el = rows::reactive_waiting_row(item, &list_ctx).into_element();
                    vec![sep, row_el]
                },
            ),
            Inset::Lead,
        )
        .into_element();
    view()
        .w_full()
        .gap(px(8.0))
        .test_id("home-needs-you")
        .child(group_header(
            t!("Needs you"),
            Some(
                badge_with(move || count.get().to_string().into())
                    .variant(BadgeVariant::Warning)
                    .test_id("home-needs-you-count"),
            ),
        ))
        .child(pet::on(ctx, pet::Perch::NeedsYou, card))
        .into_element()
}

/// The line of facts when nobody waits (§6.1 structure 2): not a button,
/// not in a card; a green dot while something works, a hollow ring
/// otherwise; its words update in place.
fn summary_line(summary: Memo<model::Summary>) -> AnyElement {
    let words = computed(move || summary_words(summary.get()));
    let working = computed(
        move || matches!(summary.get(), model::Summary::Agents { working, .. } if working > 0),
    );
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(2.0))
        .min_h(px(28.0))
        .role(AccessibilityRole::Header)
        .label(move || words.get())
        .test_id("home-summary")
        .child(dynamic(move || {
            let status = if working.get() {
                Status::Live
            } else {
                Status::Idle
            };
            untracked(move || status_dot(status))
        }))
        .child(
            TextToken::Subhead
                .apply(text(move || words.get()))
                .number_of_lines(1u32)
                .flex_shrink(1.0)
                .tabular_nums()
                .text_color(move || token("muted-foreground"))
                .accessibility_elements_hidden(true),
        )
        .into_element()
}

/// The summary's words: the facts, joined.
pub(crate) fn summary_words(summary: model::Summary) -> String {
    match summary {
        model::Summary::Agents {
            working,
            done,
            idle,
        } => {
            let mut parts = vec![t!("Nothing needs you")];
            if working > 0 {
                parts.push(t!("%lld working", arg1 = working));
            }
            if done > 0 {
                parts.push(crate::plural!("%lld done", done as i64));
            }
            if idle > 0 {
                parts.push(crate::plural!("%lld idle", idle as i64));
            }
            parts.join(" · ")
        }
        model::Summary::Online { connections } => {
            crate::plural!("%lld connections online", connections as i64)
        }
        model::Summary::NeedsYou { waiting } => {
            crate::plural!("%lld agents need you", waiting as i64)
        }
        model::Summary::Nothing => String::new(),
    }
}

/// Extra top clearance added to a non-first host card while the companion
/// perches on it: `GROUP_GAP` (24 pt) + 20 pt = 44 pt, clearing the 39 pt
/// perched figure so it never overlaps the previous card's bottom row.
const PET_CLEARANCE_EXTRA: f32 = 20.0;

/// CONNECTIONS: its title, then a card per host with a session, in the
/// order they were saved, 24 pt apart (44 pt above a non-first card holding
/// the perched companion).
fn connections_group(hosts: Memo<Vec<model::Connection>>, ctx: Ctx) -> AnyElement {
    view()
        .w_full()
        .gap(px(8.0))
        .test_id("home-connections")
        .child(group_header(t!("Connections"), None))
        .child(view().w_full().gap(px(GROUP_GAP)).child(each(
            hosts,
            |c: &model::Connection| c.id.clone(),
            move |connection, index| {
                let id = connection.with_untracked(|c| c.id.clone());
                let perched_here = {
                    let id = id.clone();
                    let perch = ctx.perch;
                    let pet_view = ctx.pet.view;
                    computed(move || {
                        index.get() > 0
                            && pet_view.with(|v| pet::visible(v.as_ref()))
                            && perch
                                .with(|p| matches!(p, Some((pet::Perch::Host(h), _)) if h == &id))
                    })
                };
                let moving_here = {
                    let id = id.clone();
                    let perch = ctx.perch;
                    let moving = ctx.pet.moving;
                    move || {
                        if moving.get()
                            && perch
                                .with(|p| matches!(p, Some((pet::Perch::Host(h), _)) if h == &id))
                        {
                            2
                        } else {
                            0
                        }
                    }
                };
                view()
                    .w_full()
                    .z_index(moving_here)
                    .mt(move || {
                        px(if perched_here.get() {
                            PET_CLEARANCE_EXTRA
                        } else {
                            0.0
                        })
                    })
                    .child(pet::on(
                        ctx.clone(),
                        pet::Perch::Host(id),
                        card::card(connection, ctx.clone()),
                    ))
            },
        )))
        .into_element()
}

/// SAVED: one card, a row per host that is not connected. Rebuilt when a
/// row's host comes or goes or what a row shows changes (an edit, a key
/// trusted since: B512), not on every change to the hosts.
fn saved_group(saved: Memo<Vec<model::Connection>>, ctx: Ctx) -> AnyElement {
    let shown = computed(move || {
        saved.with(|s| {
            s.iter()
                .map(|c| {
                    (
                        c.id.clone(),
                        c.name.clone(),
                        c.initial.clone(),
                        c.face.clone(),
                        c.creature.clone(),
                        c.emoji.clone(),
                        c.user.clone(),
                        c.host.clone(),
                        c.via_gone,
                    )
                })
                .collect::<Vec<_>>()
        })
    });
    view()
        .w_full()
        .gap(px(8.0))
        .test_id("home-saved")
        .child(group_header(t!("Saved"), None))
        .child(dynamic(move || {
            shown.with(|_| ());
            // The marks: key faces or creatures.
            let _ = ctx.creatures.get();
            let hosts = saved.get_untracked();
            let ctx = ctx.clone();
            untracked(move || {
                pet::on(
                    ctx.clone(),
                    pet::Perch::Saved,
                    rows::saved_card(hosts, &ctx),
                )
            })
        }))
        .into_element()
}

/// No connections yet (§6.1 states): the grid, the companion, what Home
/// will show, and Add connection. The egg the app's icon, What's New and
/// Settings point at waits here, in the mark's place (B746); the mark is
/// there while the companion is off.
fn empty_page(bar: BarMetrics, add: Rc<dyn Fn()>, ctx: Ctx) -> AnyElement {
    view()
        .absolute()
        .inset_0()
        .child(stage())
        .child(
            // Centred under the bar while it fits, and from the top, to
            // scroll, once it doesn't (B839): at AX5 the message reads in
            // full, and centred it ran up under the large title and down
            // past the screen's foot.
            scroll()
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(0.0))
                .top(move || bar::space(bar))
                .test_id("home-empty-scroll")
                .child(
                    view()
                        .w_full()
                        .min_h(relative(1.0))
                        .pb_safe_area()
                        .items_center()
                        .justify_center()
                        .child(
                    view()
                        .w_full()
                        .max_w(px(number("content-max-width")))
                        .items_center()
                        .child(
                            empty(t!("No connections yet"))
                                .graphic(pet::alone(ctx))
                                .message(t!(
                                    "Add a machine you can reach over SSH. Agents running there show up here."
                                ))
                                .action(
                                    button(t!("Add Connection"))
                                        .variant(Variant::Primary)
                                        .on_press(move || add())
                                        .test_id("home-add-empty"),
                                )
                                .test_id("home-empty"),
                        )
                        .child(
                            eyebrow(text(t!("The pit never closes")))
                                .accessibility_elements_hidden(true)
                                .mt(px(8.0)),
                        ),
                ),
                ),
        )
        .into_element()
}

/// The brand's grid under the empty page (`HomeStage`'s, the host's
/// `moshpit/signal-grid`), in token `grid-line` for the appearance now.
fn stage() -> AnyElement {
    native("moshpit/signal-grid")
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::None)
        .prop("color", || {
            json!(theme::hex_string(nsh_core::color::Rgba::from(color(
                token("grid-line")
            ))))
        })
        .prop("lineWidth", json!(0.6))
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> HomeState {
        HomeState {
            connections: vec![model::Connection {
                id: "C0FFEE00-0000-4000-8000-000000000001".into(),
                name: "studio".into(),
                initial: "S".into(),
                user: "cluas".into(),
                host: "studio.local".into(),
                link: model::Link::Live,
                connected_at: Some(1.0),
                control: Some(model::Control {
                    mux: model::Mux::Tmux,
                    attached: true,
                    sessions: vec![model::SessionInfo {
                        id: "$0".into(),
                        name: "work".into(),
                    }],
                    ..model::Control::default()
                }),
                ..model::Connection::default()
            }],
            version: "v1.0.9 (1)".into(),
            sidebar: false,
            jump_hosts: 0,
        }
    }

    #[test]
    fn messages_round_trip() {
        let message = Message::Home(Box::new(sample()));
        assert_eq!(Message::parse(&message.to_json()), Ok(message));
        let trees = Message::Trees(vec![TreeState {
            connection: "a".into(),
            collapsed: vec!["$1".into()],
            expanded: vec!["@2".into()],
            idle: true,
            told: true,
        }]);
        assert_eq!(Message::parse(&trees.to_json()), Ok(trees));
        // A host that keeps no idle flag yet: the group is shut.
        assert_eq!(
            Message::parse(
                r#"{"op":"trees","trees":[{"connection":"a","collapsed":[],"expanded":[]}]}"#
            ),
            Ok(Message::Trees(vec![TreeState {
                connection: "a".into(),
                ..TreeState::default()
            }]))
        );
        assert_eq!(
            Message::parse(r#"{"op":"home","connections":[],"version":""}"#),
            Ok(Message::Home(Box::default()))
        );
        let held = Message::Held(vec![model::HeldShare {
            id: "s".into(),
            connection: "a".into(),
            agent: "claude".into(),
            reason: model::HeldReason::AgentExited,
        }]);
        assert_eq!(Message::parse(&held.to_json()), Ok(held));
        assert!(
            Message::parse(r#"{"op":"held","shares":[{"id":"s","connection":"a","agent":"x","reason":"asleep"}]}"#)
                .unwrap_err()
                .contains("asleep")
        );
    }

    #[test]
    fn what_is_not_a_message_says_why() {
        let good: serde_json::Value =
            serde_json::from_str(&Message::Home(Box::new(sample())).to_json()).unwrap();
        let mut bad = good.clone();
        bad["connections"][0]["link"] = json!("asleep");
        assert!(
            Message::parse(&bad.to_string())
                .unwrap_err()
                .contains("asleep")
        );
        let mut bad = good.clone();
        bad["connections"][0]["control"]["mux"] = json!("screen");
        assert!(
            Message::parse(&bad.to_string())
                .unwrap_err()
                .contains("screen")
        );
        let mut bad = good.clone();
        bad["colour"] = json!(1);
        assert!(
            Message::parse(&bad.to_string())
                .unwrap_err()
                .contains("colour")
        );
        let mut bad = good;
        bad.as_object_mut().unwrap().remove("version");
        assert!(
            Message::parse(&bad.to_string())
                .unwrap_err()
                .contains("version")
        );
        assert!(Message::parse(r#"{"op":"settings"}"#).is_err());
        assert!(
            Message::parse(r#"{"op":"trees"}"#)
                .unwrap_err()
                .contains("trees")
        );
    }

    #[test]
    fn intents_as_the_host_reads_them() {
        assert_eq!(Intent::Settings.event(), json!({"ev": "settings"}));
        assert_eq!(
            Intent::Enter("a".into()).event(),
            json!({"ev": "enter", "connection": "a"})
        );
        assert_eq!(
            Intent::Pane {
                connection: "a".into(),
                pane: "%3".into()
            }
            .event(),
            json!({"ev": "pane", "connection": "a", "pane": "%3"})
        );
        assert_eq!(
            Intent::Sessions("a".into()).event(),
            json!({"ev": "sessions", "connection": "a"})
        );
        assert_eq!(
            Intent::KillWindow {
                connection: "a".into(),
                window: "@1".into()
            }
            .event(),
            json!({"ev": "kill-window", "connection": "a", "window": "@1"})
        );
        assert_eq!(
            Intent::DiscardShare {
                connection: "a".into(),
                share: "s".into()
            }
            .event(),
            json!({"ev": "share-discard", "connection": "a", "share": "s"})
        );
    }
}

//! The multiplexer's pickers (windows, sessions, panes; their iOS host
//! `Moshpit/UI/Terminal/MuxPickerNSHPage.swift`) in NSH: the breadcrumb's
//! segments open them, ⌘K the windows. One screen
//! for the three lists, in the host's container (a sheet at medium and
//! large heights on a phone, a 400 × 380 popover hung from the breadcrumb
//! on a regular-width iPad, as `AdaptivePresentation` presents them; NSH's
//! modals have neither detents nor popovers).
//!
//! The host owns the multiplexer: it posts the list as the controller has
//! it ([`Message`]), `{"op": "picker", "kind": "windows" | "sessions" |
//! "panes", "mux": "tmux" | "herdr", "rows": [...], "active": id}`, again
//! whenever that changes; the page says each row in the multiplexer's own
//! words ([`Vocab`]) and tells the host what the person picks:
//!
//! - `{"ev": "select", "id"}`: a row (the host switches and closes).
//! - `{"ev": "new", "name": … | null}`: the bar's ＋. A window or a session
//!   asks for its name first (blank lets the program name it); a pane is
//!   split at once (the list stays up).
//! - `{"ev": "rename", "id", "name"}`, `{"ev": "kill", "id"}`: a row's
//!   long-press menu, which is the host's (`NSHContextMenus`: NSH draws no
//!   menu of its own) on the row's `mux-picker-row-<id>`; its pick comes
//!   back as `{"op": "act", "action": "rename" | "kill", "id"}`, and the
//!   page asks for the new name (the host's text prompt, [`super::prompt`])
//!   or confirms the kill (NSH's action sheet) before telling the host.
//!
//! A pane list previews each pane but the shown one under its row: the last
//! lines its screen says ([`preview_lines`]). The host posts the screens it
//! has, and each one it reads later, as `{"op": "pictures", "panes": {id:
//! [rows]}}`.
//!
//! The list opens on the active row (centered once, as `ScrollViewReader`
//! does; a later refresh never moves it).
//!
//! The page is `docs/nsh/UI-DESIGN.md` §6.3's pickers on the `ui` layer
//! (R13): one section of rows, each the level's icon (the accent's on the
//! active row), the name over what runs in it (SF Mono), the agents' state
//! in words in its color (§2.2: never color alone), the active row ticked
//! and selected; the hint and the multiplexer's keys under it.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use nsh_core::{EllipsizeMode, prelude::*};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{
    folder::symbol,
    model::{Mux, Signal as AgentSignal},
    prompt::{Answer, Prompt, Prompts},
};
use crate::{
    channel::{self, Channel},
    home::model::display_command,
    nav_bar::{self, BarMetrics},
    screen::Screen,
    ui::{
        confirm::{ConfirmAction, ConfirmController, ConfirmSheet},
        icon::{Tone, icon},
        page::page,
        row::{PADDING_X, RowTone, row as list_row},
        section::section,
        status::Status,
        tokens::{number, token},
        typography::TextToken,
    },
};

/// Which list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Windows,
    Sessions,
    Panes,
}

/// One row, in the host's facts (the page words them).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Row {
    /// What the host knows it by (`@3`, `$1`, `%7`, herdr's `w4`).
    pub id: String,
    /// A window's or a pane's number.
    pub index: Option<u32>,
    /// A window's or a session's name.
    pub name: String,
    /// A window's panes.
    pub panes: Option<u32>,
    /// What runs in it (a window's active pane's command, a pane's).
    pub command: String,
    /// The agent in a pane (its hooks' name); a window's and the active
    /// session's: its active pane's.
    pub agent: Option<String>,
    /// Where a window's active pane works (the active session's: its active
    /// window's): what names a window tmux named after its program.
    pub path: Option<String>,
    /// The agents' signal (a window's: its panes' together).
    pub signal: Option<AgentSignal>,
    /// A session another client is attached to.
    pub attached: bool,
    /// The active session's windows, and its active window
    /// (`index:name`).
    pub windows: Option<u32>,
    pub window: Option<String>,
}

/// `{"op": "picker", …}`: the list as the controller has it.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase", default)]
pub struct Picker {
    pub kind: Kind,
    pub mux: Mux,
    /// In the order the list shows them.
    pub rows: Vec<Row>,
    /// The row the multiplexer is on.
    pub active: Option<String>,
    /// The list picks where a held share goes (B622), not where to switch:
    /// the share's agent, whose panes the host lists first. Every pane of
    /// the host's tree, each with its place (`Row::window`); no ＋, no
    /// active row.
    pub send: Option<String>,
}

/// What a row's menu picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Act {
    Rename,
    Kill,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct ActFields {
    action: Act,
    id: String,
}

/// A message from the host.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// `{"op": "picker", …}`.
    Picker(Box<Picker>),
    /// `{"op": "act", "action", "id"}`: a row's menu was picked.
    Act { action: Act, id: String },
    /// `{"op": "prompted", "id", "text"}`: the host's prompt answered.
    Prompted(Answer),
    /// `{"op": "pictures", "panes": {id: [rows]}}`: panes' screens.
    Pictures(HashMap<String, Vec<String>>),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct PicturesFields {
    panes: HashMap<String, Vec<String>>,
}

impl Message {
    /// The message of `json`, or why it is not one.
    pub fn parse(json: &str) -> Result<Message, String> {
        let (op, fields) = channel::split_op("mux-picker", json)?;
        let fields = serde_json::Value::Object(fields);
        let error = |e: serde_json::Error| format!("mux-picker: {op}: {e}");
        match op.as_str() {
            "picker" => serde_json::from_value(fields)
                .map(|p| Message::Picker(Box::new(p)))
                .map_err(error),
            "act" => serde_json::from_value::<ActFields>(fields)
                .map(|a| Message::Act {
                    action: a.action,
                    id: a.id,
                })
                .map_err(error),
            "prompted" => serde_json::from_value(fields)
                .map(Message::Prompted)
                .map_err(error),
            "pictures" => serde_json::from_value::<PicturesFields>(fields)
                .map(|p| Message::Pictures(p.panes))
                .map_err(error),
            other => Err(format!("mux-picker: no op {other:?}")),
        }
    }
}

/// A multiplexer's words for its levels and its keys
/// (`MultiplexerVocabulary`): tmux's sessions and windows, herdr's
/// workspaces and tabs.
#[derive(Debug, Clone, PartialEq)]
pub struct Vocab {
    pub session: String,
    pub sessions: String,
    pub session_lower: String,
    pub sessions_lower: String,
    pub window: String,
    pub windows: String,
    pub window_lower: String,
    pub windows_lower: String,
    /// What destroys one: tmux kills, herdr closes.
    pub kill: String,
    pub session_keys: [&'static str; 2],
    pub window_keys: [&'static str; 2],
    pub pane_keys: [&'static str; 2],
    pub session_icon: &'static str,
    pub window_icon: &'static str,
}

impl Vocab {
    /// `mux`'s words, in the language the surface shows.
    pub fn of(mux: Mux) -> Vocab {
        Self::in_locale(mux, &crate::strings::shown_language())
    }

    /// `mux`'s words in `locale` (a BCP 47 tag the app ships, falling back
    /// as the screens' text does), outside any surface too: the app's own
    /// menus and prompts word the multiplexer with these (E7c, through the
    /// ffi crate), so one list says it everywhere.
    pub fn in_locale(mux: Mux, locale: &str) -> Vocab {
        match mux {
            Mux::Herdr => Vocab {
                session: crate::tl!("Workspace", locale),
                sessions: crate::tl!("Workspaces", locale),
                session_lower: crate::tl!("workspace", locale),
                sessions_lower: crate::tl!("workspaces", locale),
                window: crate::tl!("Tab", locale),
                windows: crate::tl!("Tabs", locale),
                window_lower: crate::tl!("tab", locale),
                windows_lower: crate::tl!("tabs", locale),
                kill: crate::tl!("Close", locale),
                session_keys: ["⌃", "b w"],
                window_keys: ["⌃", "b n/p"],
                pane_keys: ["⌃", "b v"],
                session_icon: "rectangle.grid.2x2",
                window_icon: "square.on.square",
            },
            // Plain shells never show these; tmux's words are a harmless
            // default.
            Mux::Tmux | Mux::None => Vocab {
                session: crate::tl!("Session", locale),
                sessions: crate::tl!("Sessions", locale),
                session_lower: crate::tl!("session", locale),
                sessions_lower: crate::tl!("sessions", locale),
                window: crate::tl!("Window", locale),
                windows: crate::tl!("Windows", locale),
                window_lower: crate::tl!("window", locale),
                windows_lower: crate::tl!("windows", locale),
                kill: crate::tl!("Kill", locale),
                session_keys: ["⌃", "b s"],
                window_keys: ["⌃", "1-9"],
                pane_keys: ["⌃", "b q"],
                session_icon: "square.stack.3d.up",
                window_icon: "macwindow",
            },
        }
    }
}

/// What a window row is called: its number and what Home calls the window
/// (UI-DESIGN §6.1): its own name, else its pane's folder, else the agent
/// or the program running in it; the multiplexer's word and its number
/// when nothing says more (herdr names tabs after their number). Never
/// tmux's automatic name: Claude Code's binary is its version, so a window
/// it runs in said "2: 2.1.322".
pub fn window_title(
    index: u32,
    name: &str,
    command: &str,
    path: Option<&str>,
    agent: Option<&str>,
    vocab: &Vocab,
) -> String {
    numbered(
        index,
        window_called(index, name, command, path, agent),
        vocab,
    )
}

/// What Home calls a window (the name after a row's number), if anything
/// says more than its number.
fn window_called(
    index: u32,
    name: &str,
    command: &str,
    path: Option<&str>,
    agent: Option<&str>,
) -> Option<String> {
    let name = if name == index.to_string() { "" } else { name };
    super::model::project_name(name, command, path)
        .or_else(|| agent.filter(|a| !a.is_empty()).map(str::to_owned))
        .or_else(|| (!command.is_empty()).then(|| display_command(command)))
}

/// "2: trainer", or "Tab 2" with nothing to call it.
fn numbered(index: u32, called: Option<String>, vocab: &Vocab) -> String {
    match called {
        Some(called) => format!("{index}: {called}"),
        None => format!("{} {index}", vocab.window),
    }
}

/// `row`'s title when it is a window.
fn window_row_title(row: &Row, vocab: &Vocab) -> String {
    window_title(
        row.index.unwrap_or(0),
        &row.name,
        &row.command,
        row.path.as_deref(),
        row.agent.as_deref(),
        vocab,
    )
}

/// A session's name, with its id after it when another session shares
/// the name (herdr names workspaces after their folder: four at `~`).
pub fn session_title(row: &Row, rows: &[Row]) -> String {
    let twins = rows.iter().filter(|r| r.name == row.name).count();
    if twins > 1 {
        format!("{} · {}", row.name, row.id)
    } else {
        row.name.clone()
    }
}

/// The active session's window as its row's meta names it: the host says
/// `index:name`, and the active pane's program, folder and agent, which
/// name it the way a window row is named.
fn active_window_title(row: &Row, window: &str, vocab: &Vocab) -> String {
    let Some((index, name)) = window
        .split_once(':')
        .and_then(|(i, n)| i.trim().parse::<u32>().ok().map(|i| (i, n)))
    else {
        return window.to_owned();
    };
    // Beside the session's own row, never its name again (B650): "3 tabs ·
    // Tab 1", not "3 tabs · 1: moshpit" under "moshpit".
    let called = window_called(
        index,
        name,
        &row.command,
        row.path.as_deref(),
        row.agent.as_deref(),
    );
    numbered(
        index,
        crate::home::model::beside_session(called, &row.name),
        vocab,
    )
}

/// What a signal means, in words (`AgentSignal.label`).
pub fn signal_label(signal: AgentSignal) -> String {
    match signal {
        AgentSignal::Attention => t!("needs you"),
        AgentSignal::Working => t!("working"),
        AgentSignal::Done => t!("done"),
    }
}

/// A row as the list shows it: its icon, its title and its meta line.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub icon: String,
    /// A pane's number (what tmux's `display-panes` shows), drawn as plain
    /// digits in the icon's place: a boxed `N.square` symbol read as a
    /// form's checkbox rather than a number.
    pub number: Option<u32>,
    pub title: String,
    pub meta: String,
}

/// Row `row` of `picker`, in words.
pub fn shown(row: &Row, picker: &Picker, vocab: &Vocab) -> Shown {
    match picker.kind {
        Kind::Windows => {
            let panes = crate::plural!("%lld panes", i64::from(row.panes.unwrap_or(0)));
            Shown {
                icon: vocab.window_icon.to_owned(),
                number: None,
                title: window_row_title(row, vocab),
                meta: if row.command.is_empty() {
                    panes
                } else {
                    format!("{panes} · {}", display_command(&row.command))
                },
            }
        }
        Kind::Sessions => {
            let active = picker.active.as_deref() == Some(row.id.as_str());
            let meta = if active {
                // Counted in the language's own way (B652: a number glued
                // to a bare noun said "3 窗口", "3 ウィンドウ", "3 창").
                let count = i64::from(row.windows.unwrap_or(0));
                let head = if picker.mux == Mux::Herdr {
                    crate::plural!("%lld tabs", count)
                } else {
                    crate::plural!("%lld windows", count)
                };
                match &row.window {
                    Some(window) => format!("{head} · {}", active_window_title(row, window, vocab)),
                    None => head,
                }
            } else if let Some(agent) = &row.agent {
                // What runs there, as the active row's window says it.
                agent.clone()
            } else if !row.command.is_empty() {
                display_command(&row.command)
            } else if row.attached {
                t!("attached")
            } else {
                t!("detached")
            };
            Shown {
                icon: vocab.session_icon.to_owned(),
                number: None,
                title: session_title(row, &picker.rows),
                meta,
            }
        }
        Kind::Panes => {
            let index = row.index.unwrap_or(0);
            // The agent's name first: the process is often a bare version
            // number ("2.1.227"), which goes to the meta line.
            let title = match &row.agent {
                Some(agent) => agent.clone(),
                None if row.command.is_empty() => {
                    t!("pane %lld", arg1 = index.to_string())
                }
                None => row.command.clone(),
            };
            Shown {
                icon: String::new(),
                number: Some(index),
                title,
                // A share's picker lists every pane of the tree: where each
                // is, rather than its program again.
                meta: match (&row.window, &row.agent) {
                    (Some(place), _) => place.clone(),
                    (None, Some(_)) => row.command.clone(),
                    (None, None) => String::new(),
                },
            }
        }
    }
}

/// What the list's title says.
pub fn title(kind: Kind, vocab: &Vocab) -> String {
    match kind {
        Kind::Windows => vocab.windows.clone(),
        Kind::Sessions => vocab.sessions.clone(),
        Kind::Panes => t!("Select Pane"),
    }
}

/// The list's last row, which makes one more of what it lists: a tmux
/// window or a herdr tab, a session or a workspace, a pane.
pub fn new_row_title(kind: Kind, mux: Mux) -> String {
    match (kind, mux) {
        (Kind::Windows, Mux::Herdr) => t!("New tab"),
        (Kind::Windows, _) => t!("New window"),
        (Kind::Sessions, Mux::Herdr) => t!("New Workspace"),
        (Kind::Sessions, _) => t!("New Session"),
        (Kind::Panes, _) => t!("New Pane"),
    }
}

/// The footer's hint and its keys.
pub fn footer(kind: Kind, vocab: &Vocab) -> (String, [&'static str; 2]) {
    match kind {
        // The terminal's sideways swipe walks the session's panes, window
        // by window, herdr's tabs too; it never leaves the session.
        Kind::Windows | Kind::Sessions => (
            if kind == Kind::Windows {
                t!("Swipe to switch")
            } else {
                t!("Tap to switch")
            },
            if kind == Kind::Windows {
                vocab.window_keys
            } else {
                vocab.session_keys
            },
        ),
        Kind::Panes => (
            t!("Tap to focus · %@", arg1 = t!("＋ splits a new pane")),
            vocab.pane_keys,
        ),
    }
}

/// The footer's hint while the list picks a held share's pane: the panes
/// running its `agent` come first. No keys: a multiplexer's key doesn't
/// send anything.
pub fn send_hint(agent: &str) -> String {
    t!("Panes running %@ come first.", arg1 = agent)
}

/// What screen readers say for a row: its words, what its dot means, and
/// whether it is the active one.
pub fn row_label(shown: &Shown, signal: Option<AgentSignal>, active: bool) -> String {
    let mut parts = vec![shown.title.clone(), shown.meta.clone()];
    if let Some(signal) = signal {
        parts.push(signal_label(signal));
    }
    if active {
        parts.push(t!("active"));
    }
    parts.retain(|p| !p.is_empty());
    parts.join(", ")
}

/// The kill's question and its button.
pub fn kill_question(kind: Kind, row: &Row, picker: &Picker, vocab: &Vocab) -> ConfirmSheet {
    match kind {
        Kind::Sessions => {
            let name = session_title(row, &picker.rows);
            let button = t!("%@ %@", arg1 = vocab.kill, arg2 = vocab.session);
            let mut sheet =
                ConfirmSheet::new(t!("%@ “%@”?", arg1 = vocab.kill, arg2 = name), t!("Cancel"))
                    .message(t!(
                        "Everything running in this %@ stops immediately.",
                        arg1 = vocab.session_lower
                    ))
                    .symbol("xmark.octagon.fill")
                    .action(ConfirmAction::destructive("kill", button));
            if let Some(windows) = row.windows {
                let ctx = match row.panes {
                    Some(panes) => format!("{windows}w · {panes}p"),
                    None => format!("{windows}w"),
                };
                sheet = sheet.context(ctx);
            }
            sheet
        }
        _ => {
            let name = window_row_title(row, vocab);
            let button = t!("%@ %@", arg1 = vocab.kill, arg2 = vocab.window);
            let mut sheet =
                ConfirmSheet::new(t!("%@ “%@”?", arg1 = vocab.kill, arg2 = name), t!("Cancel"))
                    .message(t!(
                        "Everything running inside this %@ stops immediately.",
                        arg1 = vocab.window_lower
                    ))
                    .symbol("xmark.circle.fill")
                    .action(ConfirmAction::destructive("kill", button));
            if let Some(panes) = row.panes {
                let ctx = if panes == 1 {
                    t!("1 pane")
                } else {
                    crate::plural!("%lld panes", panes as i64)
                };
                sheet = sheet.context(ctx);
            }
            sheet
        }
    }
}

/// The New row's question: the new window's or session's name (blank: the
/// program names it).
pub fn new_prompt(kind: Kind, vocab: &Vocab) -> Prompt {
    let noun = if kind == Kind::Sessions {
        &vocab.session
    } else {
        &vocab.window
    };
    Prompt {
        title: t!("New %@", arg1 = noun),
        message: (kind == Kind::Windows).then(|| t!("Leave blank to let the program name it.")),
        placeholder: t!("Name (optional)"),
        text: String::new(),
        confirm: t!("Create"),
        cancel: t!("Cancel"),
    }
}

/// Rename's question, the field holding the name it has.
pub fn rename_prompt(kind: Kind, row: &Row, vocab: &Vocab) -> Prompt {
    let noun = if kind == Kind::Sessions {
        &vocab.session
    } else {
        &vocab.window
    };
    Prompt {
        title: t!("Rename %@", arg1 = noun),
        message: None,
        placeholder: t!("Name"),
        text: row.name.clone(),
        confirm: t!("Rename"),
        cancel: t!("Cancel"),
    }
}

/// The page's props: the surface whose channel it talks through.
#[derive(Clone, PartialEq, Props)]
pub struct ScreenProps {
    /// The surface's id ([`Channel::find`]).
    pub surface: Prop<u64>,
}

type Tell = Rc<dyn Fn(serde_json::Value)>;

/// The picker.
#[component]
pub fn MuxPickerScreen(props: ScreenProps) -> impl IntoElement {
    let channel = Channel::find(props.surface.get_untracked());
    let bar = BarMetrics::or_standard(channel.as_ref().and_then(|c| c.params().bar));
    let picker = signal(Picker::default());
    let ready = signal(false);
    let pictures = signal(HashMap::<String, Vec<String>>::new());
    let tell = tell_host(channel.clone());
    let prompts = Prompts::default();
    let confirm = ConfirmController::new();
    {
        let (tell, prompts) = (tell.clone(), prompts.clone());
        channel::hear(
            channel.as_ref(),
            Screen::MuxPicker,
            Message::parse,
            move |message| match message {
                Message::Picker(next) => {
                    if picker.with_untracked(|p| *p != *next) {
                        picker.set(*next);
                    }
                    ready.set(true);
                }
                Message::Act { action, id } => act(action, &id, picker, &tell, &prompts, confirm),
                Message::Prompted(answer) => prompts.answer(answer),
                Message::Pictures(panes) => {
                    let changed = pictures.with_untracked(|p| {
                        panes.iter().any(|(pane, rows)| p.get(pane) != Some(rows))
                    });
                    if changed {
                        pictures.update(|p| p.extend(panes));
                    }
                }
            },
        );
    }
    let scrolled = nav_bar::ScrollEdge::new();
    let kind = computed(move || picker.with(|p| p.kind));
    let mux = computed(move || picker.with(|p| p.mux));
    let list = element_ref();
    // The list opens on the active row once per presentation.
    let revealed = stored(false);
    let new: Rc<dyn Fn()> = {
        let (tell, prompts) = (tell.clone(), prompts.clone());
        Rc::new(move || {
            let (kind, mux) = picker.with_untracked(|p| (p.kind, p.mux));
            match kind {
                Kind::Panes => tell(json!({"ev": "new"})),
                Kind::Windows | Kind::Sessions => {
                    let answer_to = tell.clone();
                    prompts.ask(&*tell, new_prompt(kind, &Vocab::of(mux)), move |text| {
                        let Some(text) = text else { return };
                        let name = text.trim();
                        answer_to(json!({
                            "ev": "new",
                            "name": (!name.is_empty()).then_some(name),
                        }));
                    });
                }
            }
        })
    };
    let body = {
        let (tell, new) = (tell.clone(), new.clone());
        move || {
            let tell = tell.clone();
            let new = new.clone();
            let rows = dynamic(move || {
                let now = picker.get();
                let (tell, new) = (tell.clone(), new.clone());
                untracked(move || rows_section(&now, list, revealed, tell, new, pictures))
            });
            let foot = dynamic(move || {
                let (kind, mux) = (kind.get(), mux.get());
                let send = picker.with(|p| p.send.clone());
                untracked(move || footer_view(kind, mux, send))
            });
            page(
                bar,
                scrolled,
                "mux-picker-list",
                [view()
                    .w_full()
                    .gap(px(8.0))
                    .child(rows)
                    .child(foot)
                    .into_element()],
            )
            .element_ref(&list)
            .into_element()
        }
    };
    let can_overview = computed(move || {
        picker.with(|p| p.send.is_none() && matches!(p.kind, Kind::Windows | Kind::Panes))
    });
    let navigation = {
        let tell = tell.clone();
        dynamic(move || {
            let show_overview = can_overview.get();
            let tell = tell.clone();
            untracked(move || {
                let trailing = if show_overview {
                    let tell = tell.clone();
                    vec![nav_bar::BarButton {
                        label: t!("Pane overview"),
                        content: nav_bar::BarContent::Symbol("square.grid.2x2"),
                        enabled: computed(|| true),
                        emphasized: false,
                        test_id: "mux-picker-overview",
                        on_press: Box::new(move || tell(json!({"ev": "overview"}))),
                        menu: None,
                    }]
                } else {
                    Vec::new()
                };
                nav_bar::root_bar(nav_bar::NavBar {
                    metrics: bar,
                    back_title: String::new(),
                    title: Box::new(move || title(kind.get(), &Vocab::of(mux.get()))),
                    leading: None,
                    trailing,
                    on_back: Box::new(|| {}),
                    scrolled,
                })
                .into_element()
            })
        })
    };
    view()
        .flex_1()
        .relative()
        // The host's sheet is the background: Liquid Glass on iOS 26, the
        // app's sheet fill below.
        .test_id("mux-picker")
        .child(crate::boundary::ready_body(
            move || ready.get(),
            body,
            tell.clone(),
        ))
        .child(navigation)
        .child(confirm.overlay())
}

/// A row's menu picked `action` on row `id`: ask, then tell the host.
fn act(
    action: Act,
    id: &str,
    picker: Signal<Picker>,
    tell: &Tell,
    prompts: &Prompts,
    confirm: ConfirmController,
) {
    let Some((kind, row, snapshot)) = picker.with_untracked(|p| {
        p.rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| (p.kind, r.clone(), p.clone()))
    }) else {
        return;
    };
    // Panes have no name and are killed from Home's menus.
    if kind == Kind::Panes {
        return;
    }
    let vocab = Vocab::of(snapshot.mux);
    match action {
        Act::Rename => {
            let answer_to = tell.clone();
            let before = row.name.clone();
            let id = row.id.clone();
            prompts.ask(&**tell, rename_prompt(kind, &row, &vocab), move |text| {
                let Some(text) = text else { return };
                // A name cleared by mistake, or left as it was, renames
                // nothing (tmux would take the empty name).
                let name = text.trim();
                if name.is_empty() || name == before {
                    return;
                }
                answer_to(json!({"ev": "rename", "id": id, "name": name}));
            });
        }
        Act::Kill => {
            let sheet = kill_question(kind, &row, &snapshot, &vocab);
            let tell = tell.clone();
            let id = row.id.clone();
            confirm.ask(sheet, move |choice| {
                if choice.as_deref() == Some("kill") {
                    tell(json!({"ev": "kill", "id": id}));
                }
            });
        }
    }
}

/// What tells the host `event` (`{"ev": …}`), if the page has a channel.
fn tell_host(channel: Option<Arc<Channel>>) -> Tell {
    Rc::new(move |event| {
        if let Some(channel) = &channel {
            channel.tell(&event);
        }
    })
}

/// The tone the agents' state is said in (§2.2).
fn signal_tone(signal: AgentSignal) -> Tone {
    match signal {
        AgentSignal::Attention => Tone::Warning,
        AgentSignal::Working => Tone::Success,
        AgentSignal::Done => Tone::Info,
    }
}

/// The dot beside the agents' state.
fn signal_status(signal: AgentSignal) -> Status {
    match signal {
        AgentSignal::Attention => Status::Attention,
        AgentSignal::Working => Status::Working,
        AgentSignal::Done => Status::Done,
    }
}

/// The picker's rows on one card, the active one checked and opened in
/// view, and last the row that makes a new one (none in a share's
/// picker: it sends to a pane, it makes nothing).
fn rows_section(
    picker: &Picker,
    list: ElementRef,
    revealed: Stored<bool>,
    tell: Tell,
    new: Rc<dyn Fn()>,
    pictures: Signal<HashMap<String, Vec<String>>>,
) -> AnyElement {
    let vocab = Vocab::of(picker.mux);
    let mut card = section().test_id("mux-picker-rows");
    for row in &picker.rows {
        let active = picker.active.as_deref() == Some(row.id.as_str());
        let shown = shown(row, picker, &vocab);
        let id = row.id.clone();
        let tell = tell.clone();
        let mut item = list_row(shown.title.clone())
            .leading(row_lead(&shown, active))
            .check(move || active)
            .on_press({
                let id = id.clone();
                move || tell(json!({"ev": "select", "id": id}))
            })
            .test_id(&format!("mux-picker-row-{id}"));
        if !shown.meta.is_empty() {
            item = item.subtitle(shown.meta.clone()).mono_subtitle();
        }
        if let Some(signal) = row.signal {
            item = item
                .value(signal_label(signal))
                .value_tone(signal_tone(signal))
                .value_dot(signal_status(signal));
        }
        if picker.kind == Kind::Panes
            && picker.send.is_none()
            && picker.active.as_deref() != Some(row.id.as_str())
        {
            item = item.below(pane_preview(row.id.clone(), pictures));
        }
        let inset = item.inset();
        let target = element_ref();
        // Opened on the active row: once, centered, as soon as it is laid
        // out.
        let reveal = move || {
            if !active || revealed.with(|r| *r) {
                return;
            }
            revealed.replace(true);
            drop(spawn(async move {
                let (Some(row), Some(scroll)) = (target.measure().await, list.measure().await)
                else {
                    return;
                };
                let room = scroll.frame.size.height.0;
                let top = row.page.y.0 - scroll.page.y.0;
                let bottom = top + row.frame.size.height.0;
                // Already in view: leave it.
                if top >= 0.0 && bottom <= room {
                    return;
                }
                let y = (top - (room - row.frame.size.height.0) / 2.0).max(0.0);
                list.scroll_to(point(px(0.0), px(y)), false);
            }));
        };
        card = card.item(
            view()
                .w_full()
                .element_ref(&target)
                .on_layout(move |_: &Bounds<Points>| reveal())
                .child(item),
            inset,
        );
    }
    if picker.send.is_none() {
        let item = list_row(new_row_title(picker.kind, picker.mux))
            .leading(icon(symbol("plus")).tone(Tone::Primary))
            .tone(RowTone::Primary)
            .on_press(move || new())
            .test_id("mux-picker-new");
        let inset = item.inset();
        card = card.item(item, inset);
    }
    card.into_element()
}

/// How many lines of a pane's screen its row previews.
pub const PREVIEW_LINES: usize = 2;

/// Whether `line` is a rule: an agent's input box edge, a divider.
fn is_rule(line: &str) -> bool {
    let count = line.chars().count();
    let ruled = line
        .chars()
        .filter(|c| matches!(c, '─' | '━' | '═' | '╌' | '┄' | '-' | '—' | '▔' | '▁'))
        .count();
    count >= 8 && ruled * 10 >= count * 8
}

/// What a pane's screen says last, as its row previews it: the last
/// [`PREVIEW_LINES`] lines with words. An agent's input box at the bottom
/// (a rule in the last eight lines: Claude's, Codex's) is cut with
/// everything under it (the empty prompt, the mode line), so the preview is
/// what the agent said, not the box it waits in; box edges, rules and a
/// bare prompt say nothing either.
pub fn preview_lines(rows: &[String]) -> Vec<String> {
    let mut end = rows.len();
    while end > 0 && rows[end - 1].trim().is_empty() {
        end -= 1;
    }
    if let Some(top) = (end.saturating_sub(8)..end).find(|&i| is_rule(rows[i].trim())) {
        end = top;
    }
    let mut lines: Vec<String> = rows[..end]
        .iter()
        .rev()
        .map(|row| {
            row.trim_matches(|c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '║'))
                .to_owned()
        })
        .filter(|line| {
            !line.is_empty()
                && !is_rule(line)
                && !matches!(line.as_str(), ">" | "›" | "❯" | "$" | "%" | "#")
        })
        .take(PREVIEW_LINES)
        .collect();
    lines.reverse();
    lines
}

/// Pane `pane`'s preview under its row: what its screen says last
/// ([`preview_lines`]), a line each, in the terminal's face; nothing until
/// the host has the screen. The shown pane has none: its screen is behind
/// the sheet. Decorative (the row says its words).
fn pane_preview(pane: String, pictures: Signal<HashMap<String, Vec<String>>>) -> AnyElement {
    let id = format!("mux-picker-preview-{pane}");
    let lines = computed(move || {
        pictures.with(|p| {
            p.get(&pane)
                .map(|rows| preview_lines(rows))
                .unwrap_or_default()
        })
    });
    dynamic(move || {
        let lines = lines.get();
        if lines.is_empty() {
            return view().into_element();
        }
        let mut column = view().w_full().min_w(px(0.0)).test_id(&id);
        for line in lines {
            column = column.child(
                TextToken::MonoFootnote
                    .apply(text(line))
                    .number_of_lines(1u32)
                    .text_overflow(EllipsizeMode::Tail)
                    .min_w(px(0.0))
                    .text_color(move || token("muted-foreground")),
            );
        }
        column.into_element()
    })
    .into_element()
}

/// A row's leading lane: its symbol, or a pane's number as plain digits,
/// in the accent on the active row.
fn row_lead(shown: &Shown, active: bool) -> AnyElement {
    let tone = if active { Tone::Primary } else { Tone::Muted };
    match shown.number {
        Some(number) => TextToken::Body
            .apply(text(number.to_string()))
            .font_weight(FontWeight::SEMIBOLD)
            .tabular_nums()
            .text_center()
            .w(px(crate::ui::row::LEADING))
            .text_color(move || token(tone.token()))
            .test_id(&format!("mux-picker-number-{number}"))
            .into_element(),
        None => icon(symbol(&shown.icon)).tone(tone).into_element(),
    }
}

/// Under the card: the hint, and the multiplexer's keys at the trailing
/// edge (none while the list picks a held share's pane: `send`).
fn footer_view(kind: Kind, mux: Mux, send: Option<String>) -> AnyElement {
    let vocab = Vocab::of(mux);
    let (hint, keys) = match send {
        Some(agent) => (send_hint(&agent), None),
        None => {
            let (hint, keys) = footer(kind, &vocab);
            (hint, Some(keys))
        }
    };
    view()
        .flex_row()
        .items_start()
        .gap(px(12.0))
        .px(px(PADDING_X))
        .test_id("mux-picker-footer")
        .child(
            TextToken::Footnote
                .apply(text(hint))
                .text_color(move || token("muted-foreground"))
                .flex_1()
                .flex_shrink(1.0),
        )
        .child(
            view()
                .flex_row()
                .gap(px(4.0))
                .flex_shrink_0()
                .children(keys.into_iter().flatten().map(key_chip)),
        )
        .into_element()
}

/// A key the hint names: SF Mono on `secondary`, `radius-xs`.
fn key_chip(label: &'static str) -> AnyElement {
    view()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(number("radius-xs")))
        .border_curve(BorderCurve::Continuous)
        .bg(move || token("secondary"))
        .child(
            TextToken::MonoCaption
                .apply(text(label))
                .number_of_lines(1u32)
                .text_color(move || token("secondary-foreground")),
        )
        .into_element()
}

#[cfg(test)]
mod tests {
    //! What needs no engine; the words in the app's languages, and the page
    //! itself, are `ui/tests/mux_picker.rs`'s.
    use super::*;

    /// The Swift `MultiplexerVocabulary` suite's cases, kept when it went
    /// (E7c): each multiplexer names its levels and destroys things in its
    /// own words and draws its own symbols; a plain shell falls back to
    /// tmux's; any language the app ships, outside a surface.
    #[test]
    fn each_multiplexer_speaks_its_own_words_in_any_language() {
        let tmux = Vocab::in_locale(Mux::Tmux, "en");
        let herdr = Vocab::in_locale(Mux::Herdr, "en");
        assert_eq!(
            (tmux.session.as_str(), tmux.window.as_str()),
            ("Session", "Window")
        );
        assert_eq!(
            (herdr.session.as_str(), herdr.window.as_str()),
            ("Workspace", "Tab")
        );
        assert_eq!(
            (tmux.session_lower.as_str(), herdr.window_lower.as_str()),
            ("session", "tab")
        );
        assert_eq!((tmux.kill.as_str(), herdr.kill.as_str()), ("Kill", "Close"));
        assert_eq!(tmux.window_icon, "macwindow");
        assert_ne!(herdr.window_icon, tmux.window_icon);
        assert_ne!(herdr.session_icon, tmux.session_icon);
        let none = Vocab::in_locale(Mux::None, "en");
        assert_eq!(none.session, tmux.session, "a plain shell says tmux's");
        let zh = Vocab::in_locale(Mux::Herdr, "zh-Hans");
        assert_eq!(
            (zh.session.as_str(), zh.window.as_str(), zh.kill.as_str()),
            ("工作区", "标签页", "关闭")
        );
    }

    /// tmux's or herdr's words in English, without an engine.
    fn english(mux: Mux) -> Vocab {
        let herdr = mux == Mux::Herdr;
        let w = |tmux: &str, herdr_word: &str| (if herdr { herdr_word } else { tmux }).to_owned();
        Vocab {
            session: w("Session", "Workspace"),
            sessions: w("Sessions", "Workspaces"),
            session_lower: w("session", "workspace"),
            sessions_lower: w("sessions", "workspaces"),
            window: w("Window", "Tab"),
            windows: w("Windows", "Tabs"),
            window_lower: w("window", "tab"),
            windows_lower: w("windows", "tabs"),
            kill: w("Kill", "Close"),
            session_keys: ["⌃", "b s"],
            window_keys: ["⌃", "1-9"],
            pane_keys: ["⌃", "b q"],
            session_icon: if herdr {
                "rectangle.grid.2x2"
            } else {
                "square.stack.3d.up"
            },
            window_icon: if herdr {
                "square.on.square"
            } else {
                "macwindow"
            },
        }
    }

    #[test]
    fn messages_parse_and_bad_ones_are_refused() {
        let message = Message::parse(
            r#"{"op":"picker","kind":"windows","mux":"tmux","active":"@1",
                "rows":[{"id":"@1","index":1,"name":"agents","panes":2,"command":"zsh","signal":"working"}]}"#,
        )
        .unwrap();
        let Message::Picker(p) = message else {
            panic!("{message:?}")
        };
        assert_eq!(p.rows[0].panes, Some(2));
        assert_eq!(p.rows[0].signal, Some(AgentSignal::Working));
        assert_eq!(
            Message::parse(r#"{"op":"act","action":"kill","id":"@2"}"#),
            Ok(Message::Act {
                action: Act::Kill,
                id: "@2".into()
            })
        );
        assert_eq!(
            Message::parse(r#"{"op":"prompted","id":3,"text":null}"#),
            Ok(Message::Prompted(Answer { id: 3, text: None }))
        );
        assert!(Message::parse(r#"{"op":"act","action":"zap","id":"@2"}"#).is_err());
        assert!(Message::parse(r#"{"op":"picker","kind":"tabs"}"#).is_err());
        assert!(Message::parse(r#"{"op":"picker","rows":[{"id":"a","colour":1}]}"#).is_err());
        assert!(Message::parse(r#"{"op":"pick"}"#).is_err());
    }

    #[test]
    fn a_window_says_each_thing_once() {
        let herdr = english(Mux::Herdr);
        assert_eq!(window_title(1, "1", "", None, None, &herdr), "Tab 1");
        assert_eq!(window_title(2, "", "", None, None, &herdr), "Tab 2");
        let tmux = english(Mux::Tmux);
        assert_eq!(
            window_title(3, "logs", "tail", None, None, &tmux),
            "3: logs"
        );
    }

    #[test]
    fn a_window_is_named_the_home_way_never_by_a_version() {
        let tmux = english(Mux::Tmux);
        // tmux named it after Claude Code's binary: its folder says more.
        assert_eq!(
            window_title(
                2,
                "2.1.322",
                "2.1.322",
                Some("/home/dev/src/trainer"),
                Some("claude"),
                &tmux
            ),
            "2: trainer"
        );
        // No folder (the home directory): the agent, then the program.
        assert_eq!(
            window_title(
                2,
                "2.1.322",
                "2.1.322",
                Some("/home/dev"),
                Some("claude"),
                &tmux
            ),
            "2: claude"
        );
        assert_eq!(
            window_title(2, "2.1.322", "2.1.322", None, None, &tmux),
            "2: claude"
        );
        assert_eq!(window_title(4, "zsh", "zsh", None, None, &tmux), "4: zsh");
        // A name someone gave it wins over the folder.
        assert_eq!(
            window_title(1, "agents", "zsh", Some("/home/dev/src/api"), None, &tmux),
            "1: agents"
        );
    }

    #[test]
    fn twin_sessions_carry_their_ids() {
        let row = |id: &str, name: &str| Row {
            id: id.into(),
            name: name.into(),
            ..Row::default()
        };
        let rows = vec![row("w1", "~"), row("w4", "~"), row("w5", "api")];
        assert_eq!(session_title(&rows[0], &rows), "~ · w1");
        assert_eq!(session_title(&rows[1], &rows), "~ · w4");
        assert_eq!(session_title(&rows[2], &rows), "api");
    }
}

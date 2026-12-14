//! Home's rows (`docs/nsh/UI-DESIGN.md` §6.1, decision 4): R3's rows on
//! their fixed lanes, each one target.
//!
//! ```text
//! [mark 28] [project                    ] [state / time] [›]
//!           [agent · ~/path (mono)      ]
//! ```
//!
//! An agent's row is called by its project (R5's names), its agent and
//! where it works under it; its value is its state: waiting `2m` in amber,
//! working `● 12m` (the dot breathes), done in blue, idle nothing. Screen
//! readers hear "api, claude, working 12 minutes, ~/src/api".

use nsh_core::prelude::*;

use super::{
    Ctx, Intent,
    model::{
        AgentRow, AgentState, Connection, GlobalAgentRow, HostRow, Link, Mux, OtherPane,
        QuietFailureReason, WaitingRow, pane_icon,
    },
    swipe::{self, Action, Tint},
};
use crate::ui::{
    icon::{Tone, icon},
    mark::{MarkSize, agent_identity_mark, agent_mark, host_mark},
    row::{Row, row},
    section::{Inset, section},
    status::Status,
};

/// The dot an agent's state shows as.
pub(crate) fn status_of(state: AgentState) -> Status {
    match state {
        AgentState::NeedsYou => Status::Attention,
        AgentState::Working => Status::Working,
        AgentState::Done => Status::Done,
        AgentState::Idle => Status::Idle,
    }
}

/// The state's word, as screen readers hear it within the row's sentence
/// ("api, claude, working 12 minutes, ~/src/api"). The lower-case keys are
/// the agent's states in the word list (`crates/copy`: "done" is 已完成,
/// "Done" the button's 完成).
fn state_word(state: AgentState) -> String {
    match state {
        AgentState::NeedsYou => t!("needs you"),
        AgentState::Working => t!("working"),
        AgentState::Done => t!("done"),
        AgentState::Idle => t!("idle"),
    }
}

/// `path` as the user reads it: under the login's home, `~` for it
/// (`/home/dev/src/api` for `dev` is `~/src/api`).
pub(crate) fn short_path(path: &str, user: &str) -> String {
    let homes = [
        format!("/home/{user}"),
        format!("/Users/{user}"),
        if user == "root" {
            "/root".to_owned()
        } else {
            String::new()
        },
    ];
    for home in homes.iter().filter(|h| !h.is_empty()) {
        if path == home {
            return "~".to_owned();
        }
        if let Some(rest) = path.strip_prefix(&format!("{home}/")) {
            return format!("~/{rest}");
        }
    }
    path.to_owned()
}

/// Whole minutes from `since` to `now`: what a row's time says ("2m",
/// "1h 12m"; "now" under a minute).
fn elapsed(since: Option<f64>, now: f64) -> String {
    super::model::elapsed_label(since, now, &t!("now")).unwrap_or_default()
}

/// The same time in words, for screen readers ("12 minutes", "1 hour 12
/// minutes").
pub(crate) fn spoken(since: Option<f64>, now: f64) -> String {
    let Some(since) = since else {
        return String::new();
    };
    let minutes = (((now - since) as i64) / 60).max(0);
    if minutes < 60 {
        return crate::plural!("%lld minutes", minutes);
    }
    let hours = crate::plural!("%lld hours", minutes / 60);
    match minutes % 60 {
        0 => hours,
        rest => format!("{hours} {}", crate::plural!("%lld minutes", rest)),
    }
}

/// Pane `pane`'s swipe tray on `connection` (B499): its Rename and its
/// kill while the host is live with a multiplexer, else none.
pub(crate) fn pane_tray_of(connection: &Connection, pane: &str) -> Vec<Action> {
    match &connection.control {
        Some(control) if connection.link == Link::Live => swipe::worded(
            swipe::pane_tray(&connection.id, pane, swipe::pane_renames(control, pane)),
            control.mux,
        ),
        _ => Vec::new(),
    }
}

/// `r` (pane `pane`'s row on `connection`) in its swipe tray, if it has
/// one.
fn in_tray(r: Row, connection: &str, pane: &str, tray: Vec<Action>, ctx: &Ctx) -> Row {
    if tray.is_empty() {
        return r;
    }
    let (key, open, tell) = (format!("pane:{connection}:{pane}"), ctx.open, ctx.teller());
    r.wrapped(move |content| swipe::tray_row(key, open, tray, tell, content))
}

/// An agent's row; `host` named in its subtitle (NEEDS YOU's rows); its
/// swipe tray `tray`.
fn agent_with_id(
    agent_row: AgentRow,
    user: String,
    host: Option<String>,
    tray: Vec<Action>,
    ctx: &Ctx,
    test_id: String,
) -> Row {
    let AgentRow {
        connection,
        pane,
        title,
        agent,
        path,
        state,
        since,
        window_index,
        session_name,
        task_title,
    } = agent_row;
    let now = ctx.now;
    let location = match (&host, session_name.is_empty(), window_index) {
        (Some(host), false, Some(idx)) => format!("{host} › {session_name}·#{idx}"),
        (Some(host), true, Some(idx)) => format!("{host} › #{idx}"),
        (Some(host), _, None) => host.clone(),
        (None, _, _) => String::new(),
    };
    let lead = match (&task_title, &host) {
        (Some(task), _) => task.clone(),
        (None, Some(host)) => format!("{agent} · {host}"),
        (None, None) => agent.clone(),
    };
    let shown_path = path.as_deref().map(|p| short_path(p, &user));
    let trailing_mono = if !location.is_empty() && task_title.is_some() {
        Some(location)
    } else {
        shown_path
            .clone()
            .or_else(|| (!location.is_empty()).then_some(location))
    };
    let mut r = row(title.clone()).leading(agent_identity_mark(&agent, status_of(state)));
    r = match trailing_mono {
        Some(right_meta) => {
            let lead = lead.clone();
            r.subtitle_parts(
                move || lead.clone().into(),
                move || right_meta.clone().into(),
            )
        }
        None => r.subtitle(lead.clone()),
    };
    r = match state {
        AgentState::NeedsYou => r
            .value_with(move || elapsed(since, now.get()).into())
            .value_tone(Tone::Warning),
        AgentState::Working => r
            .value_with(move || elapsed(since, now.get()).into())
            .value_dot(Status::Working)
            .value_tone(Tone::Foreground),
        AgentState::Done => r.value(t!("done")).value_token("done-text"),
        AgentState::Idle => r.value(t!("idle")).value_tone(Tone::Subtle),
    };
    let said = {
        let (title, agent, host, path) = (title, agent, host, shown_path);
        move || -> SharedString {
            let mut words = vec![title.clone(), agent.clone()];
            words.extend(host.clone());
            let state_now = match state {
                AgentState::Idle | AgentState::Done => state_word(state),
                _ => format!("{} {}", state_word(state), spoken(since, now.get())),
            };
            words.push(state_now);
            words.extend(path.clone());
            words.join(", ").into()
        }
    };
    let r = in_tray(r, &connection, &pane, tray, ctx);
    let ctx = ctx.clone();
    r.label_with(said)
        .chevron()
        .on_press(move || {
            ctx.ask(Intent::Pane {
                connection: connection.clone(),
                pane: pane.clone(),
            })
        })
        .test_id(&test_id)
}

fn agent(
    agent_row: AgentRow,
    user: String,
    host: Option<String>,
    tray: Vec<Action>,
    ctx: &Ctx,
) -> Row {
    let id = format!("home-pane-{}-{}", agent_row.connection, agent_row.pane);
    agent_with_id(agent_row, user, host, tray, ctx, id)
}

/// An agent row inside Home's cross-host Global Agent Radar.
pub(crate) fn radar_row(item: GlobalAgentRow, tray: Vec<Action>, ctx: &Ctx) -> Row {
    let id = format!("home-radar-pane-{}-{}", item.row.connection, item.row.pane);
    agent_with_id(item.row, item.user, Some(item.host), tray, ctx, id)
}

/// A waiting agent in NEEDS YOU: its host in the middle of its subtitle
/// (`claude · gpu-01 · ~/src/trainer`).
pub(crate) fn waiting_row(waiting: WaitingRow, user: String, tray: Vec<Action>, ctx: &Ctx) -> Row {
    let WaitingRow {
        row: agent_row,
        host,
    } = waiting;
    agent(agent_row, user, Some(host), tray, ctx)
}

/// A row of a live host's card (R5's [`HostRow`]): an agent, the working
/// agents past the first six, the idle group, another pane, all sessions.
pub(crate) fn host_row(host_row: HostRow, connection: &Connection, ctx: &Ctx) -> Row {
    let id = connection.id.clone();
    let user = connection.user.clone();
    match host_row {
        HostRow::Agent(a) => {
            let tray = pane_tray_of(connection, &a.pane);
            agent(a, user, None, tray, ctx)
        }
        HostRow::MoreWorking(n) => row(crate::plural!("%lld more working", n as i64))
            .leading(agent_mark(Status::Working))
            .chevron()
            .on_press(ctx.asking(Intent::Sessions(id.clone())))
            .test_id(&format!("home-more-working-{id}")),
        HostRow::Idle {
            count,
            titles,
            more,
            expanded,
        } => {
            let mut names = titles.join(", ");
            if more > 0 {
                names.push_str(&format!(" +{more}"));
            }
            let ctx = ctx.clone();
            let toggle = id.clone();
            row(crate::plural!("%lld idle", count as i64))
                .leading(icon("square.stack").tone(Tone::Muted))
                .subtitle(names)
                .disclosure(move || expanded)
                .on_press(move || ctx.toggle_idle(&toggle))
                .test_id(&format!("home-idle-{id}"))
        }
        HostRow::Other(other) => {
            let tray = pane_tray_of(connection, &other.pane);
            other_pane(other, &id, &user, tray, ctx)
        }
        HostRow::All { mux, count } => row(match mux {
            Mux::Tmux => t!("All sessions"),
            Mux::Herdr => t!("All workspaces"),
        })
        .value(count.to_string())
        .chevron()
        .on_press(ctx.asking(Intent::Sessions(id.clone())))
        .side_action(new_session_button(mux, &id, ctx))
        .test_id(&format!("home-all-{id}")),
    }
}

/// ＋ beside "All sessions ›" (herdr: workspaces): a new session, named
/// first by the host's prompt. A muted 44 pt symbol before the chevron, as
/// UIKit's detail button sits before one, rather than a row of its own:
/// the card keeps its shape (a full-width row read as out of place on the
/// card), and the action sits on the row whose list it adds to. The
/// long-press menus keep theirs.
pub(crate) fn new_session_button(mux: Mux, connection: &str, ctx: &Ctx) -> AnyElement {
    crate::ui::button::pill_icon_button(
        "plus",
        match mux {
            Mux::Tmux => t!("New Session"),
            Mux::Herdr => t!("New Workspace"),
        },
    )
    .on_press(ctx.asking(Intent::NewSession(connection.to_owned())))
    .test_id(&format!("home-new-session-{connection}"))
    .into_element()
}

fn quiet_failure_words(reason: QuietFailureReason) -> String {
    match reason {
        QuietFailureReason::Dns => t!("Host not found · Check address"),
        QuietFailureReason::Refused => t!("Connection refused · Check port"),
        QuietFailureReason::Auth => t!("Sign-in failed · Check credentials"),
        QuietFailureReason::HostKey => t!("Host key needs review"),
        QuietFailureReason::Config => t!("Connection needs setup"),
        QuietFailureReason::Timeout => t!("Timed out · Tap to retry"),
        QuietFailureReason::Biometry => t!("Locked · Tap to unlock"),
        QuietFailureReason::Other => t!("Offline · Tap to retry"),
    }
}

fn quiet_failure_offers_edit(reason: QuietFailureReason) -> bool {
    matches!(
        reason,
        QuietFailureReason::Dns
            | QuietFailureReason::Refused
            | QuietFailureReason::Auth
            | QuietFailureReason::Config
    )
}

fn saved_edit_button(connection: &str, ctx: &Ctx) -> AnyElement {
    crate::ui::button::pill_icon_button("pencil", t!("Edit…"))
        .on_press(ctx.asking(Intent::Edit(connection.to_owned())))
        .test_id(&format!("home-saved-edit-{connection}"))
        .into_element()
}

/// Deduplicates `program · path` when a shell prompt sets the pane command to
/// `user@host:<path>` repeating `path`, keeping clean single-line monospace paths.
fn other_subtitle_parts(
    program: &str,
    shown_path: Option<&str>,
    raw_path: Option<&str>,
) -> (String, Option<String>) {
    let Some(shown) = shown_path else {
        return (program.to_owned(), None);
    };
    let trimmed = program.trim();
    let prompt_path = trimmed
        .split_once('@')
        .and_then(|(_, rest)| rest.split_once(':'))
        .map(|(_, path)| path.trim());
    let redundant = trimmed == shown
        || raw_path.is_some_and(|raw| trimmed == raw)
        || prompt_path.is_some_and(|p| {
            p == shown
                || p == "~" && shown == "~"
                || raw_path.is_some_and(|raw| p == raw || raw.ends_with(p.trim_start_matches('~')))
        });
    if redundant {
        (shown.to_owned(), None)
    } else {
        (program.to_owned(), Some(shown.to_owned()))
    }
}

/// A pane with no agent: called by its folder, `program · ~/path` under
/// it, the program's symbol before it.
fn other_pane(other: OtherPane, connection: &str, user: &str, tray: Vec<Action>, ctx: &Ctx) -> Row {
    let OtherPane {
        pane,
        program,
        title,
        path,
    } = other;
    let shown = path.as_deref().map(|p| short_path(p, user));
    let (lead, tail) = other_subtitle_parts(&program, shown.as_deref(), path.as_deref());
    let mut r = row(title).leading(icon(pane_icon(&program)).tone(Tone::Muted));
    r = match tail {
        Some(right) => r.subtitle_parts(move || lead.clone().into(), move || right.clone().into()),
        None => {
            let single = r.subtitle(lead);
            if shown.is_some() {
                single.mono_subtitle()
            } else {
                single
            }
        }
    };
    let connection = connection.to_owned();
    let id = format!("home-pane-{connection}-{pane}");
    in_tray(r, &connection, &pane, tray, ctx)
        .chevron()
        .on_press(ctx.asking(Intent::Pane { connection, pane }))
        .test_id(&id)
}

/// "Jump hosts (N)": one row at the end of the list, opening the
/// connections that are jump hosts only.
pub(crate) fn jump_hosts_card(count: Memo<u32>, ctx: &Ctx) -> AnyElement {
    let ask: std::rc::Rc<dyn Fn()> = std::rc::Rc::new(ctx.asking(Intent::JumpHosts));
    dynamic(move || {
        let n = count.get();
        let ask = ask.clone();
        untracked(move || {
            section()
                .item(
                    row(t!("Jump hosts (%lld)", arg1 = n.to_string()))
                        .leading(icon("arrow.triangle.branch").tone(Tone::Muted))
                        .chevron()
                        .on_press(move || ask())
                        .test_id("home-jump-hosts")
                        .into_element(),
                    Inset::Lead,
                )
                .into_element()
        })
    })
    .into_element()
}

/// SAVED's card: a row per host not connected (its mark, its name, `user@host`,
/// a chevron), connecting it on a tap; Edit and Delete in its swipe tray
/// and the host's long press (`home-head-<connection>`).
pub(crate) fn saved_card(hosts: Vec<Connection>, ctx: &Ctx) -> AnyElement {
    let mut card = section();
    let creatures = ctx.creatures.get_untracked();
    for host in hosts {
        let id = host.id.clone();
        let face = match &host.creature {
            Some(creature) if creatures => Some(creature.clone()),
            _ => host.face.clone(),
        };
        let mut saved = row(host.name.clone())
            .leading(
                host_mark(host.initial.clone())
                    .face(face)
                    .emoji(host.emoji.clone())
                    .size(MarkSize::Sm),
            )
            .subtitle(if host.via_gone {
                t!("Jump host deleted")
            } else {
                format!("{}@{}", host.user, host.host)
            })
            .mono_subtitle()
            .chevron()
            .on_press(ctx.asking(if host.via_gone {
                // Its jump host was deleted: the form, at JUMP HOST, not a
                // dial that can only fail.
                Intent::Edit(id.clone())
            } else {
                Intent::Connect(id.clone())
            }))
            .test_id(&format!("connection-card-{}", host.name));
        if !host.via_gone
            && let Some(reason) = host.quiet_failure
        {
            saved = saved.detail(move || quiet_failure_words(reason).into());
            if quiet_failure_offers_edit(reason) {
                saved = saved.side_action(saved_edit_button(&id, ctx));
            }
        }
        let tray = vec![
            Action {
                title: t!("Edit…"),
                symbol: "pencil",
                tint: Tint::Accent,
                intent: Intent::Edit(id.clone()),
                row: None,
            },
            Action {
                title: t!("Delete…"),
                symbol: "trash",
                tint: Tint::Danger,
                intent: Intent::Delete(id.clone()),
                row: None,
            },
        ];
        let element = view()
            .w_full()
            .test_id(&format!("home-head-{id}"))
            .child(swipe::tray_row(
                format!("saved:{id}"),
                ctx.open,
                tray,
                ctx.teller(),
                saved.into_element(),
            ));
        card = card.item(element, Inset::Lead);
    }
    card.into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_under_the_login_reads_from_home() {
        assert_eq!(short_path("/home/dev/src/api", "dev"), "~/src/api");
        assert_eq!(short_path("/home/dev", "dev"), "~");
        assert_eq!(short_path("/Users/me/code/x", "me"), "~/code/x");
        assert_eq!(short_path("/root/work", "root"), "~/work");
        assert_eq!(short_path("/home/devops/x", "dev"), "/home/devops/x");
        assert_eq!(short_path("/srv/app", "dev"), "/srv/app");
    }

    #[test]
    fn shell_prompt_matching_path_does_not_duplicate_subtitle() {
        assert_eq!(
            other_subtitle_parts(
                "dev@example.com:~/code/google",
                Some("~/code/google"),
                Some("/Users/dev/code/google"),
            ),
            ("~/code/google".to_owned(), None)
        );
        assert_eq!(
            other_subtitle_parts("dev@example.com:~", Some("~"), Some("/Users/dev")),
            ("~".to_owned(), None)
        );
        assert_eq!(
            other_subtitle_parts("zsh", Some("~/code/google"), Some("/Users/dev/code/google")),
            ("zsh".to_owned(), Some("~/code/google".to_owned()))
        );
    }
}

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
    Ctx, Intent, animate_region,
    model::{
        AgentRow, AgentState, Connection, GlobalAgentRow, HostRow, Link, Mux, QuietFailureReason,
        WaitingRow, pane_icon,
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

/// Stable key for an item in a live host card's [`HostRow`] list so [`each`]
/// keeps existing rows alive across state/title/count updates.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum HostRowKey {
    Agent(String),
    MoreWorking,
    Idle,
    Other(String),
    All { mux: Mux, has_lead: bool },
}

impl HostRowKey {
    pub(crate) fn of(row: &HostRow, has_lead: bool) -> Self {
        match row {
            HostRow::Agent(a) => Self::Agent(a.pane.clone()),
            HostRow::MoreWorking(_) => Self::MoreWorking,
            HostRow::Idle { .. } => Self::Idle,
            HostRow::Other(o) => Self::Other(o.pane.clone()),
            HostRow::All { mux, .. } => Self::All {
                mux: *mux,
                has_lead,
            },
        }
    }
}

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

fn agent_subtitle_parts(
    a: &AgentRow,
    user: &str,
    host: Option<&str>,
) -> (String, String, Option<String>) {
    let location = match (host, a.session_name.is_empty(), a.window_index) {
        (Some(host), false, Some(idx)) => format!("{host} › {}·#{idx}", a.session_name),
        (Some(host), true, Some(idx)) => format!("{host} › #{idx}"),
        (Some(host), _, None) => host.to_owned(),
        (None, _, _) => String::new(),
    };
    let lead = match (&a.task_title, host) {
        (Some(task), _) => task.clone(),
        (None, Some(host)) => format!("{} · {host}", a.agent),
        (None, None) => a.agent.clone(),
    };
    let shown_path = a.path.as_deref().map(|p| short_path(p, user));
    let trailing_mono = if !location.is_empty() && a.task_title.is_some() {
        location
    } else {
        shown_path
            .clone()
            .or_else(|| (!location.is_empty()).then_some(location))
            .unwrap_or_default()
    };
    (lead, trailing_mono, shown_path)
}

/// An agent's row, bound reactively so status/title/elapsed updates apply in
/// place without tearing down the row subtree.
pub(crate) fn reactive_agent_row(
    agent_sig: Memo<AgentRow>,
    user: Memo<String>,
    host: Option<Memo<String>>,
    tray: Vec<Action>,
    ctx: &Ctx,
    test_id: String,
) -> Row {
    let (connection, pane) = agent_sig.with_untracked(|a| (a.connection.clone(), a.pane.clone()));
    let now = ctx.now;
    let mark_key = computed(move || agent_sig.with(|a| (a.agent.clone(), status_of(a.state))));
    let leading = dynamic(move || {
        let (agent, status) = mark_key.get();
        untracked(move || agent_identity_mark(&agent, status))
    });
    let sub = computed(move || {
        let user = user.get();
        let host_val = host.map(|h| h.get());
        agent_sig.with(|a| agent_subtitle_parts(a, &user, host_val.as_deref()))
    });
    let r = row(agent_sig.with_untracked(|a| a.title.clone()))
        .title_with(move || agent_sig.with(|a| a.title.clone().into()))
        .leading(leading)
        .subtitle_parts(
            move || sub.with(|(lead, _, _)| lead.clone().into()),
            move || sub.with(|(_, right, _)| right.clone().into()),
        )
        .value_with(move || {
            agent_sig.with(|a| match a.state {
                AgentState::NeedsYou | AgentState::Working => elapsed(a.since, now.get()).into(),
                AgentState::Done => t!("done").into(),
                AgentState::Idle => t!("idle").into(),
            })
        })
        .value_dot_with(move || {
            agent_sig.with(|a| (a.state == AgentState::Working).then_some(Status::Working))
        })
        .value_token_with(move || {
            agent_sig.with(|a| match a.state {
                AgentState::NeedsYou => Tone::Warning.token(),
                AgentState::Working => Tone::Foreground.token(),
                AgentState::Done => "done-text",
                AgentState::Idle => Tone::Subtle.token(),
            })
        });
    let said = move || -> SharedString {
        let host_val = host.map(|h| h.get());
        let shown_path = sub.with(|(_, _, p)| p.clone());
        agent_sig.with(|a| {
            let mut words = vec![a.title.clone(), a.agent.clone()];
            words.extend(host_val);
            let state_now = match a.state {
                AgentState::Idle | AgentState::Done => state_word(a.state),
                _ => format!("{} {}", state_word(a.state), spoken(a.since, now.get())),
            };
            words.push(state_now);
            words.extend(shown_path);
            words.join(", ").into()
        })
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

/// An agent row inside Home's cross-host Global Agent Radar.
pub(crate) fn reactive_radar_row(
    item: ReadSignal<(GlobalAgentRow, Vec<Action>)>,
    ctx: &Ctx,
) -> Row {
    let tray = item.with_untracked(|(_, tray)| tray.clone());
    let test_id = item
        .with_untracked(|(g, _)| format!("home-radar-pane-{}-{}", g.row.connection, g.row.pane));
    let agent_sig = computed(move || item.with(|(g, _)| g.row.clone()));
    let user_sig = computed(move || item.with(|(g, _)| g.user.clone()));
    let host_sig = computed(move || item.with(|(g, _)| g.host.clone()));
    reactive_agent_row(agent_sig, user_sig, Some(host_sig), tray, ctx, test_id)
}

/// A waiting agent in NEEDS YOU, updating in place.
pub(crate) fn reactive_waiting_row(
    item: ReadSignal<(WaitingRow, String, Vec<Action>)>,
    ctx: &Ctx,
) -> Row {
    let tray = item.with_untracked(|(_, _, tray)| tray.clone());
    let test_id =
        item.with_untracked(|(w, _, _)| format!("home-pane-{}-{}", w.row.connection, w.row.pane));
    let agent_sig = computed(move || item.with(|(w, _, _)| w.row.clone()));
    let user_sig = computed(move || item.with(|(_, u, _)| u.clone()));
    let host_sig = computed(move || item.with(|(w, _, _)| w.host.clone()));
    reactive_agent_row(agent_sig, user_sig, Some(host_sig), tray, ctx, test_id)
}

/// A row of a live host's card (R5's [`HostRow`]), keyed by [`HostRowKey`]
/// so field/status updates stay in place.
pub(crate) fn reactive_host_row(
    row_sig: ReadSignal<(HostRow, bool)>,
    connection: ReadSignal<Connection>,
    card_ref: ElementRef,
    ctx: &Ctx,
) -> Row {
    let id = connection.with_untracked(|c| c.id.clone());
    let user = computed(move || connection.with(|c| c.user.clone()));
    let initial = row_sig.with_untracked(|(r, has_lead)| (r.clone(), *has_lead));
    match initial {
        (HostRow::Agent(fallback), _) => {
            let pane = fallback.pane.clone();
            let tray = connection.with_untracked(|c| pane_tray_of(c, &pane));
            let agent_sig = computed(move || {
                row_sig.with(|(r, _)| match r {
                    HostRow::Agent(a) => a.clone(),
                    _ => fallback.clone(),
                })
            });
            let test_id = format!("home-pane-{id}-{pane}");
            reactive_agent_row(agent_sig, user, None, tray, ctx, test_id)
        }
        (HostRow::MoreWorking(_), _) => row("")
            .title_with(move || {
                let n = row_sig.with(|(r, _)| match r {
                    HostRow::MoreWorking(n) => *n,
                    _ => 0,
                });
                crate::plural!("%lld more working", n as i64).into()
            })
            .leading(agent_mark(Status::Working))
            .chevron()
            .on_press(ctx.asking(Intent::Sessions(id.clone())))
            .test_id(&format!("home-more-working-{id}")),
        (HostRow::Idle { .. }, _) => {
            let toggle_ctx = ctx.clone();
            let toggle_id = id.clone();
            let idle_info = computed(move || {
                row_sig.with(|(r, _)| match r {
                    HostRow::Idle {
                        count,
                        titles,
                        more,
                        expanded,
                    } => {
                        let mut names = titles.join(", ");
                        if *more > 0 {
                            names.push_str(&format!(" +{more}"));
                        }
                        (*count, names, *expanded)
                    }
                    _ => (0, String::new(), false),
                })
            });
            row("")
                .title_with(move || {
                    let count = idle_info.with(|(c, _, _)| *c);
                    crate::plural!("%lld idle", count as i64).into()
                })
                .leading(icon("square.stack").tone(Tone::Muted))
                .subtitle_with(move || idle_info.with(|(_, names, _)| names.clone().into()))
                .disclosure(move || idle_info.with(|(_, _, expanded)| *expanded))
                .on_press(move || {
                    animate_region(&card_ref);
                    toggle_ctx.toggle_idle(&toggle_id);
                })
                .test_id(&format!("home-idle-{id}"))
        }
        (HostRow::Other(fallback), _) => {
            let pane = fallback.pane.clone();
            let tray = connection.with_untracked(|c| pane_tray_of(c, &pane));
            let other_sig = computed(move || {
                row_sig.with(|(r, _)| match r {
                    HostRow::Other(o) => o.clone(),
                    _ => fallback.clone(),
                })
            });
            let icon_name = computed(move || other_sig.with(|o| pane_icon(&o.program)));
            let leading = dynamic(move || {
                let sym = icon_name.get();
                untracked(move || icon(sym).tone(Tone::Muted).into_element())
            });
            let sub = computed(move || {
                let user = user.get();
                other_sig.with(|o| {
                    let shown = o.path.as_deref().map(|p| short_path(p, &user));
                    let (lead, tail) =
                        other_subtitle_parts(&o.program, shown.as_deref(), o.path.as_deref());
                    match tail {
                        Some(right) => (lead, right),
                        None if shown.is_some() => (String::new(), lead),
                        None => (lead, String::new()),
                    }
                })
            });
            let test_id = format!("home-pane-{id}-{pane}");
            let r = row("")
                .title_with(move || other_sig.with(|o| o.title.clone().into()))
                .leading(leading)
                .subtitle_parts(
                    move || sub.with(|(lead, _)| lead.clone().into()),
                    move || sub.with(|(_, right)| right.clone().into()),
                );
            in_tray(r, &id, &pane, tray, ctx)
                .chevron()
                .on_press(ctx.asking(Intent::Pane {
                    connection: id,
                    pane,
                }))
                .test_id(&test_id)
        }
        (HostRow::All { mux, .. }, has_lead) => {
            let mut r = row(match mux {
                Mux::Tmux => t!("All sessions"),
                Mux::Herdr => t!("All workspaces"),
            })
            .value_with(move || {
                row_sig
                    .with(|(r, _)| match r {
                        HostRow::All { count, .. } => *count,
                        _ => 0,
                    })
                    .to_string()
                    .into()
            })
            .chevron()
            .on_press(ctx.asking(Intent::Sessions(id.clone())))
            .side_action(new_session_button(mux, &id, ctx))
            .test_id(&format!("home-all-{id}"));
            if has_lead {
                r = r.reserve_leading();
            }
            r
        }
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

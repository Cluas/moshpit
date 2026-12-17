//! A host's card on Home (`docs/nsh/UI-DESIGN.md` §6.1 structure 3): its
//! head over what its session has.
//!
//! The head: the host's mark (its state on the corner) · its name and
//! transport · `user@host · 3h` (a "1 waiting" badge at the end while one
//! of its agents waits) · ⋯ (Open, Edit…, Disconnect, Delete…). A tap on
//! the head opens the terminal where it was, or reconnects a host whose
//! session is gone. The body is R5's [`card_body`]: the agents by state
//! and the rest, or one row saying the host connects, is lost, failed, or
//! stalled, or herdr's version-skew banner.
//!
//! The head stays as it is while the host changes (its words follow); the
//! body is made again when its rows change, the layout animating (§6.1
//! motion), with a success tap when the host comes up.

use std::cell::Cell;

use nsh_core::{EllipsizeMode, prelude::*};
use serde_json::json;

use super::{
    ConsentPrompt, Ctx, Intent, agent_word, animate_region,
    model::{
        CardBody, Connection, FailureReason, Link, Mismatch, Mux, Unreachable, UnreachableReason,
        card_body,
    },
    rows::{self, HostRowKey},
    swipe::{self, Action, Tint},
};
use crate::ui::{
    button::{Size, Variant, button},
    feedback::{SpinnerSize, separator, spinner},
    icon::{IconSize, Tone, icon},
    mark::host_mark,
    motion::Duration,
    notice::{BannerTone, banner},
    row::{PADDING_X, RowTone, row},
    section::{Inset, SectionVariant, section},
    status::{BadgeVariant, Status, badge},
    tokens::token,
    typography::TextToken,
};

/// The head's least height: a 40 pt mark and 12 pt above and below.
const HEAD_HEIGHT: f32 = 68.0;
/// ⋯'s square: the touch target.
const MORE: f32 = 44.0;

#[derive(Debug, Clone, PartialEq)]
enum CardBodyKind {
    None,
    Collapsed {
        mux: Mux,
        has_idle: bool,
    },
    Rows,
    Connecting {
        mux: Option<Mux>,
    },
    Disconnecting,
    Reconnect {
        lost_at: Option<f64>,
        reason: Option<FailureReason>,
        unreachable: Option<Unreachable>,
        leg: Option<String>,
    },
    EditConnection {
        reason: FailureReason,
    },
    RetryAttach,
    Mismatch(Mismatch),
    OpenTerminal,
}

impl CardBodyKind {
    fn from(body: &Option<CardBody>) -> Self {
        match body {
            None => Self::None,
            Some(CardBody::Rows(_)) => Self::Rows,
            Some(CardBody::Connecting { mux }) => Self::Connecting { mux: *mux },
            Some(CardBody::Disconnecting) => Self::Disconnecting,
            Some(CardBody::Reconnect {
                lost_at,
                reason,
                unreachable,
                leg,
            }) => Self::Reconnect {
                lost_at: *lost_at,
                reason: *reason,
                unreachable: unreachable.clone(),
                leg: leg.clone(),
            },
            Some(CardBody::EditConnection { reason }) => Self::EditConnection { reason: *reason },
            Some(CardBody::RetryAttach) => Self::RetryAttach,
            Some(CardBody::Mismatch(m)) => Self::Mismatch(m.clone()),
            Some(CardBody::OpenTerminal) => Self::OpenTerminal,
        }
    }
}

/// Connection `connection`'s card.
pub(crate) fn card(connection: ReadSignal<Connection>, ctx: Ctx) -> AnyElement {
    let (id, name) = connection.with_untracked(|c| (c.id.clone(), c.name.clone()));
    let card_ref = element_ref();
    let body = {
        let (ctx, id) = (ctx.clone(), id.clone());
        computed(move || {
            let open = ctx.idle_open(&id);
            connection.with(|c| {
                let fallback = agent_word();
                let next_body = card_body(c, open, &fallback);
                let expanded = ctx.card_expanded(c, &fallback);
                let collapsed_meta = match (&next_body, expanded) {
                    (Some(CardBody::Rows(_)), false) => c
                        .control
                        .as_ref()
                        .map(|ctrl| (ctrl.mux, super::model::idle_agent_count(c, &fallback) > 0)),
                    _ => None,
                };
                (next_body, expanded, collapsed_meta)
            })
        })
    };
    let body_kind = computed(move || {
        body.with(
            |(next_body, expanded, collapsed_meta)| match (next_body, *expanded) {
                (Some(CardBody::Rows(_)), false) => match collapsed_meta {
                    Some((mux, has_idle)) => CardBodyKind::Collapsed {
                        mux: *mux,
                        has_idle: *has_idle,
                    },
                    None => CardBodyKind::None,
                },
                _ => CardBodyKind::from(next_body),
            },
        )
    });
    let first = Cell::new(true);
    let was_connecting = Cell::new(false);
    let consent_for_host = {
        let (consent, id) = (ctx.consent, id.clone());
        computed(move || {
            let live = connection.with(|c| c.link == Link::Live && !c.disconnecting);
            if !live {
                return None;
            }
            consent.with(|c| c.clone().filter(|p| p.connection == id))
        })
    };
    let shown = {
        let ctx = ctx.clone();
        dynamic(move || {
            let kind = body_kind.get();
            let prompt = consent_for_host.get();
            let connecting = matches!(kind, CardBodyKind::Connecting { .. });
            if !first.replace(false) {
                animate_region(&card_ref);
                // The host came up: its rows arrive with a success tap.
                if was_connecting.get()
                    && matches!(
                        kind,
                        CardBodyKind::Rows
                            | CardBodyKind::Collapsed { .. }
                            | CardBodyKind::OpenTerminal
                    )
                {
                    haptic(Haptic::Notification(HapticNotification::Success));
                }
            }
            was_connecting.set(connecting);
            let ctx = ctx.clone();
            untracked(move || {
                let main = match kind {
                    CardBodyKind::Rows => {
                        let rows_with_lead = computed(move || {
                            body.with(|(b, _, _)| match b {
                                Some(CardBody::Rows(host_rows)) => {
                                    let has_lead = host_rows
                                        .iter()
                                        .any(|r| !matches!(r, super::model::HostRow::All { .. }));
                                    host_rows
                                        .iter()
                                        .cloned()
                                        .map(|r| (r, has_lead))
                                        .collect::<Vec<_>>()
                                }
                                _ => Vec::new(),
                            })
                        });
                        let row_keys = computed(move || {
                            rows_with_lead.with(|items| {
                                items
                                    .iter()
                                    .map(|(r, has_lead)| HostRowKey::of(r, *has_lead))
                                    .collect::<Vec<_>>()
                            })
                        });
                        let first_keys = Cell::new(true);
                        effect(move || {
                            row_keys.with(|_| ());
                            if !first_keys.replace(false) {
                                animate_region(&card_ref);
                            }
                        });
                        let row_ctx = ctx.clone();
                        view()
                            .w_full()
                            .child(each(
                                rows_with_lead,
                                |(r, has_lead)| HostRowKey::of(r, *has_lead),
                                move |item, index| {
                                    let row_el = rows::reactive_host_row(
                                        item, connection, card_ref, &row_ctx,
                                    )
                                    .into_element();
                                    let sep = when(
                                        move || index.get() > 0,
                                        || separator(Inset::Lead.points()),
                                    )
                                    .into_element();
                                    vec![sep, row_el]
                                },
                            ))
                            .into_element()
                    }
                    CardBodyKind::Collapsed { mux, has_idle } => {
                        collapsed_view(mux, has_idle, connection, &card_ref, &ctx)
                    }
                    kind => {
                        let conn = connection.get_untracked();
                        static_body_view(kind, &conn, &ctx)
                    }
                };
                match prompt {
                    Some(prompt) => {
                        let host_name = connection.with_untracked(|c| c.name.clone());
                        view()
                            .w_full()
                            .child(consent_strip(prompt, &host_name, &ctx))
                            .child(main)
                            .into_element()
                    }
                    None => main,
                }
            })
        })
    };
    view()
        .w_full()
        .element_ref(&card_ref)
        .child(
            section()
                .variant(SectionVariant::Card)
                .head(head(connection, ctx))
                .item(shown, Inset::Content)
                .test_id(&format!("home-card-{name}")),
        )
        .into_element()
}

/// The dot a connection's state shows on its mark.
fn mark_status(connection: &Connection) -> Option<Status> {
    match connection.link {
        Link::Saved => None,
        Link::Live => Some(Status::Live),
        Link::Connecting | Link::Reconnecting | Link::Attaching => Some(Status::Connecting),
        Link::Stalled => Some(Status::Error),
        Link::Dead if connection.failure.is_some() => Some(Status::Error),
        Link::Dead => Some(Status::Offline),
    }
}

/// The state's word, for screen readers on the head.
fn state_word(link: Link) -> String {
    match link {
        Link::Live | Link::Stalled => t!("Online"),
        Link::Connecting | Link::Reconnecting | Link::Attaching => t!("Connecting…"),
        Link::Dead | Link::Saved => t!("Offline"),
    }
}

/// How long the session has been up: minutes under an hour, then hours
/// ("25m", "3h").
fn uptime(connected_at: f64, now: f64) -> String {
    let minutes = (((now - connected_at) / 60.0) as i64).max(1);
    if minutes < 60 {
        format!("{minutes}m")
    } else {
        format!("{}h", minutes / 60)
    }
}

/// The transport's badge: `SSH` or `mosh`. mosh that fell back to SSH
/// (the host has no mosh-server) runs over SSH and doesn't roam: `SSH`
/// (B519), in the warning's colours ([`fell_back`]).
fn transport(connection: &Connection) -> &'static str {
    if connection.mosh && !connection.degraded {
        "mosh"
    } else {
        "SSH"
    }
}

/// The connection asked for mosh and got SSH.
fn fell_back(connection: &Connection) -> bool {
    connection.mosh && connection.degraded
}

/// The head: the target (mark, name, transport, the line under it), ⋯,
/// the swipe tray (Edit, Disconnect, Delete), and the identifier the
/// host's long press finds (`home-head-<connection>`).
fn head(connection: ReadSignal<Connection>, ctx: Ctx) -> AnyElement {
    let id = connection.with_untracked(|c| c.id.clone());
    // B512: the name and the mark follow the connection, so an edit or a
    // key trusted since shows at once.
    let name = computed(move || connection.with(|c| c.name.clone()));
    // The identifiers keep the name the card was made with.
    let named = name.get_untracked();
    let looks = computed(move || {
        connection.with(|c| {
            (
                c.initial.clone(),
                c.face.clone(),
                c.creature.clone(),
                c.emoji.clone(),
            )
        })
    });
    // With the pixel companion on, the mark is the key's creature.
    let creatures = ctx.creatures;
    let now = ctx.now;
    let link = computed(move || connection.with(|c| c.link));
    let waiting = computed(move || connection.with(Connection::waiting));
    let first_waiting = computed(move || connection.with(Connection::first_waiting_pane));
    let status = computed(move || connection.with(mark_status));
    let address = computed(move || connection.with(|c| format!("{}@{}", c.user, c.host)));
    let up = computed(move || {
        connection.with(|c| {
            (c.link == Link::Live)
                .then_some(c.connected_at)
                .flatten()
                .map(|at| uptime(at, now.get()))
        })
    });
    let mark = dynamic(move || {
        let status = status.get();
        let (initial, face, creature, emoji) = looks.get();
        // With Pixel Companion on, the key's creature stands for its face.
        let face = match creature {
            Some(creature) if creatures.get() => Some(creature),
            _ => face,
        };
        untracked(move || {
            let mark = host_mark(initial).face(face).emoji(emoji);
            match status {
                Some(status) => mark.status(status),
                None => mark,
            }
        })
    });
    let transport_badge = computed(move || connection.with(|c| (transport(c), fell_back(c))));
    // From AX1 the head's two lines wrap (B838): the name takes the lines
    // it needs and the transport goes under it when the two don't fit; the
    // address takes its own line and what follows it (the uptime, the
    // waiting badge) goes under it. At AX5 the transport beside the name
    // cut "build-box" to 161 pt, and "1 件があなた待ち" ran off the screen
    // and left the address no width. Below AX1 the lines are as they were.
    let accessible = computed(|| crate::face::category(font_scale()) >= crate::face::AX1);
    let lines = dynamic(move || {
        let wrap = accessible.get();
        untracked(move || {
            let mut name_words = TextToken::Headline
                .apply(text(move || name.get()))
                .number_of_lines(u32::from(!wrap))
                .flex_shrink(1.0)
                .text_color(move || token("foreground"));
            let mut name_line = view().flex_row().items_center().gap(px(8.0)).min_w(px(0.0));
            if wrap {
                name_words = name_words.min_w(px(0.0));
                name_line = name_line.flex_wrap();
            }
            let name_line = name_line.child(name_words).child(dynamic(move || {
                let (words, fell_back) = transport_badge.get();
                untracked(move || {
                    let badge = badge(words).mono();
                    if fell_back {
                        badge.variant(BadgeVariant::Warning)
                    } else {
                        // Quiet outline keeps normal SSH/mosh low-noise so
                        // warning/fallback badges and waiting agents stand out.
                        badge.variant(BadgeVariant::Outline)
                    }
                })
            }));
            let mut second_line = view().flex_row().items_center().gap(px(6.0)).min_w(px(0.0));
            if wrap {
                second_line = second_line.flex_wrap();
            }
            let second_line = second_line
                .child(
                    TextToken::MonoSubhead
                        .apply(text(move || address.get()))
                        .number_of_lines(1u32)
                        .text_overflow(EllipsizeMode::Middle)
                        .flex_shrink(1.0)
                        .min_w(px(0.0))
                        .text_color(move || token("muted-foreground")),
                )
                .child(when(
                    move || waiting.get() == 0 && up.with(Option::is_some),
                    move || {
                        TextToken::Subhead
                            .apply(text(move || format!("· {}", up.get().unwrap_or_default())))
                            .number_of_lines(1u32)
                            .flex_shrink_0()
                            .tabular_nums()
                            .text_color(move || token("muted-foreground"))
                    },
                ));
            view()
                .flex_1()
                .min_w(px(0.0))
                .gap(px(3.0))
                .child(name_line)
                .child(second_line)
        })
    });
    let label = {
        move || -> SharedString {
            let state = if connection.with(|c| c.disconnecting) {
                t!("Disconnecting")
            } else {
                state_word(link.get())
            };
            let mut words = vec![
                name.get(),
                connection.with(transport).to_owned(),
                state,
                address.get(),
            ];
            let n = waiting.get();
            if n > 0 {
                words.push(crate::plural!("%lld waiting", n as i64));
            }
            words.join(", ").into()
        }
    };
    let tap = {
        let (ctx, id) = (ctx.clone(), id.clone());
        move || match link.get_untracked() {
            // Its teardown is under way: nothing to enter or connect until
            // it is over (B535); the card says so.
            _ if connection.with_untracked(|c| c.disconnecting) => {}
            Link::Dead => ctx.ask(Intent::Connect(id.clone())),
            Link::Saved => ctx.ask(Intent::Connect(id.clone())),
            _ => ctx.ask(Intent::Enter(id.clone())),
        }
    };
    let target = view()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(14.0))
        .min_h(px(HEAD_HEIGHT))
        .pl(px(PADDING_X))
        .py(px(12.0))
        .role(AccessibilityRole::Button)
        .label(label)
        .on_press(tap)
        .transition_colors()
        .duration(Duration::Instant.ms())
        .active(|s| s.bg(move || token("accent")))
        .focus_visible(|s| s.bg(move || token("accent")))
        .test_id(&format!("connection-card-{named}"))
        .child(mark)
        .child(lines);
    let waiting_pill = {
        let (ctx, id, named) = (ctx.clone(), id.clone(), named.clone());
        move || {
            let n = waiting.get();
            if n == 0 {
                return view().into_element();
            }
            let (ctx, id, named) = (ctx.clone(), id.clone(), named.clone());
            untracked(move || {
                let words = crate::plural!("%lld waiting", n as i64);
                let label = words.clone();
                view()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .flex_shrink(if accessible.get_untracked() { 1.0 } else { 0.0 })
                    .max_w(relative(1.0))
                    .min_w(px(MORE))
                    .min_h(px(MORE))
                    .px(px(4.0))
                    .role(AccessibilityRole::Button)
                    .label(label)
                    .on_press(move || {
                        if connection.with_untracked(|c| c.disconnecting) {
                            return;
                        }
                        if let Some(pane) = first_waiting.get_untracked() {
                            ctx.ask(Intent::Pane {
                                connection: id.clone(),
                                pane,
                            });
                        } else {
                            ctx.ask(Intent::Enter(id.clone()));
                        }
                    })
                    .test_id(&format!("card-waiting-{named}"))
                    .child(badge(words).variant(BadgeVariant::Warning))
                    .into_element()
            })
        }
    };
    let inline_waiting = {
        let waiting_pill = waiting_pill.clone();
        when(
            move || !accessible.get() && waiting.get() > 0,
            move || dynamic(waiting_pill.clone()),
        )
    };
    let stacked_waiting = {
        let waiting_pill = waiting_pill;
        when(
            move || accessible.get() && waiting.get() > 0,
            move || {
                view()
                    .w_full()
                    .flex_row()
                    .items_center()
                    .px(px(PADDING_X))
                    .pb(px(8.0))
                    .child(dynamic(waiting_pill.clone()))
            },
        )
    };
    let top_row = view()
        .w_full()
        .flex_row()
        .items_center()
        .pr(px(8.0))
        .child(target)
        .child(inline_waiting)
        .child(more(connection, &named, ctx.clone()));
    let row = view()
        .w_full()
        .bg(move || token("surface-elevated"))
        .child(top_row)
        .child(stacked_waiting);
    let dead_initial = connection.with_untracked(|c| c.link == Link::Dead);
    let tray = vec![
        Action {
            title: t!("Edit…"),
            symbol: "pencil",
            tint: Tint::Accent,
            intent: Intent::Edit(id.clone()),
            row: None,
        },
        if dead_initial {
            Action {
                title: t!("Dismiss"),
                symbol: "xmark.circle",
                tint: Tint::Warn,
                intent: Intent::DismissDead(id.clone()),
                row: None,
            }
        } else {
            Action {
                title: t!("Disconnect"),
                symbol: "bolt.slash",
                tint: Tint::Warn,
                intent: Intent::Disconnect(id.clone()),
                row: None,
            }
        },
        Action {
            title: t!("Delete…"),
            symbol: "trash",
            tint: Tint::Danger,
            intent: Intent::Delete(id.clone()),
            row: None,
        },
    ];
    view()
        .w_full()
        .test_id(&format!("home-head-{id}"))
        .child(swipe::tray_row(
            format!("head:{id}"),
            ctx.open,
            tray,
            ctx.teller(),
            row.into_element(),
        ))
        .into_element()
}

/// ⋯ (§6.1 decision 4: the head's only second button): the host's menu
/// (`moshpit/action-menu`) of Open (Connect for a host whose session is
/// gone), Edit…, Disconnect, and Delete… apart.
fn more(connection: ReadSignal<Connection>, name: &str, ctx: Ctx) -> AnyElement {
    let name = name.to_owned();
    let menu_state = computed(move || {
        connection.with(|c| {
            (
                c.disconnecting,
                c.link,
                c.control.as_ref().map(|ctrl| ctrl.mux),
            )
        })
    });
    let menu = dynamic(move || {
        // Its disconnect under way: a spinner in ⋯'s place, and no menu
        // (B535).
        let (disconnecting, link, mux) = menu_state.get();
        if disconnecting {
            return untracked(|| {
                view()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .child(spinner(SpinnerSize::Sm))
                    .test_id("card-disconnecting-spinner")
                    .into_element()
            });
        }
        let id = connection.with_untracked(|c| c.id.clone());
        let (ctx, name) = (ctx.clone(), name.clone());
        untracked(move || {
            let item = |id: &str, title: String, image: &str, group: u8| {
                json!({
                    "id": id, "title": title, "image": image,
                    "destructive": id == "delete", "group": group,
                })
            };
            let mut items = vec![if link == Link::Dead {
                item("connect", t!("Connect"), "terminal", 0)
            } else {
                item("open", t!("Open"), "terminal", 0)
            }];
            if link == Link::Live && mux == Some(Mux::Herdr) {
                items.push(item("new-agent-task", t!("New Agent Task…"), "sparkles", 0));
            }
            if link == Link::Stalled {
                items.push(item(
                    "open-plain-shell",
                    t!("Open a plain shell"),
                    "terminal",
                    0,
                ));
            }
            if link == Link::Live {
                items.push(item(
                    "host-setup",
                    t!("Host Setup…"),
                    "wrench.and.screwdriver",
                    0,
                ));
                if mux.is_some() {
                    items.push(item("refresh", t!("Refresh"), "arrow.clockwise", 0));
                }
            }
            items.push(item("edit", t!("Edit…"), "pencil", 0));
            if link == Link::Dead {
                items.push(item("dismiss", t!("Dismiss"), "xmark.circle", 0));
            } else {
                items.push(item("disconnect", t!("Disconnect"), "bolt.slash", 0));
            }
            items.push(item("delete", t!("Delete…"), "trash", 1));
            let menu = native("moshpit/action-menu")
                .absolute()
                .inset_0()
                .prop("items", json!(items))
                .prop("identifier", json!(format!("card-menu-{name}")))
                .prop("label", json!(t!("More")))
                .on_native_event(move |event: &NativeEvent| {
                    let id = id.clone();
                    let intent = match event.data.as_str() {
                        _ if &*event.name != "select" => return,
                        Some("open") => Intent::Enter(id),
                        Some("connect") => Intent::Connect(id),
                        Some("new-agent-task") => Intent::NewAgentTask(id),
                        Some("open-plain-shell") => Intent::OpenPlainShell(id),
                        Some("host-setup") => Intent::HostSetup(id),
                        Some("refresh") => Intent::Refresh(id),
                        Some("edit") => Intent::Edit(id),
                        Some("dismiss") => Intent::DismissDead(id),
                        Some("disconnect") => Intent::Disconnect(id),
                        Some("delete") => Intent::Delete(id),
                        _ => return,
                    };
                    ctx.ask(intent);
                });
            view()
                .absolute()
                .inset_0()
                .items_center()
                .justify_center()
                .child(
                    icon("ellipsis")
                        .size(IconSize::Md)
                        .tone(Tone::Muted)
                        .into_element(),
                )
                .child(menu)
                .into_element()
        })
    });
    view()
        .relative()
        .w(px(MORE))
        .h(px(MORE))
        .flex_shrink_0()
        .child(menu)
        .into_element()
}

/// Why a connection failed, in the screen's words (the closed set of
/// reasons the session layer gives; `Other` says nothing more).
fn reason_words(reason: FailureReason) -> Option<String> {
    Some(match reason {
        FailureReason::Auth => t!("Sign-in failed"),
        FailureReason::HostKey => t!("Host key not confirmed"),
        FailureReason::HostKeyChanged => t!("The host's key changed"),
        FailureReason::Unreachable => t!("Couldn't reach the host"),
        FailureReason::Timeout => t!("Timed out"),
        FailureReason::Proxy => t!("The proxy didn't connect"),
        // Never a direct dial instead (F1).
        FailureReason::ViaDeleted => {
            t!("The connection this one goes through was deleted. Pick another in Edit.")
        }
        FailureReason::ViaChained => t!(
            "The connection this one goes through goes through another itself. Pick one that connects directly, in Edit."
        ),
        FailureReason::ViaUnresolved => t!(
            "This connection goes through another, but which one couldn't be told. Pick it again in Edit."
        ),
        FailureReason::Other => return None,
    })
}

/// What didn't answer and why, in full (B801, the alert's words from B740):
/// the reason with the host (and the port, for a refusal); where the Local
/// Network switch is, when the permission may be why.
fn unreachable_words(u: &Unreachable) -> String {
    let host = u.host.clone();
    match (u.why, u.local_network) {
        (UnreachableReason::Refused, _) => t!(
            "%@ refused the connection on port %@. Check the port, and that SSH is running there.",
            arg1 = host,
            arg2 = u.port.to_string()
        ),
        (UnreachableReason::NoAddress, true) => t!(
            "Couldn't find %@ on your local network. Check the name, and that Moshpit may use the local network: Settings → Privacy & Security → Local Network.",
            arg1 = host
        ),
        (UnreachableReason::NoAddress, false) => {
            t!("Couldn't find %@. Check the host name.", arg1 = host)
        }
        (_, true) => t!(
            "Couldn't reach %@ on your local network. Check that it's on, and that Moshpit may use the local network: Settings → Privacy & Security → Local Network.",
            arg1 = host
        ),
        (UnreachableReason::TimedOut, false) => t!(
            "%@ didn't answer. Check the address, that the host is on, and your VPN if it sits behind one.",
            arg1 = host
        ),
        (UnreachableReason::NoRoute, false) => t!(
            "There's no route to %@ from this network. Check your connection, and your VPN if the host sits behind one.",
            arg1 = host
        ),
        (UnreachableReason::Other, false) => {
            t!("Couldn't reach the server. Check the host, port, and that it's online.")
        }
    }
}

/// "Lost 25 minutes ago" (minutes, then hours, then days), "Lost just now"
/// under a minute.
fn lost_words(lost_at: f64, now: f64) -> String {
    let minutes = ((now - lost_at) / 60.0) as i64;
    if minutes < 1 {
        t!("Lost just now")
    } else if minutes < 60 {
        crate::plural!("Lost %lld minutes ago", minutes)
    } else if minutes < 24 * 60 {
        crate::plural!("Lost %lld hours ago", minutes / 60)
    } else {
        crate::plural!("Lost %lld days ago", minutes / (24 * 60))
    }
}

/// Folded single-row summary of a multi-host idle card, updating counts in place.
fn collapsed_view(
    mux: Mux,
    has_idle: bool,
    connection: ReadSignal<Connection>,
    card_ref: &ElementRef,
    ctx: &Ctx,
) -> AnyElement {
    let id = connection.with_untracked(|c| c.id.clone());
    let title = match mux {
        Mux::Tmux => t!("All sessions"),
        Mux::Herdr => t!("All workspaces"),
    };
    let mut r = row(title)
        .value_with(move || {
            connection.with(|c| {
                c.control
                    .as_ref()
                    .map_or(0, |ctrl| ctrl.sessions.len())
                    .to_string()
                    .into()
            })
        })
        .disclosure(move || false)
        .side_action(rows::new_session_button(mux, &id, ctx))
        .on_press({
            let ctx = ctx.clone();
            let id = id.clone();
            let card_ref = *card_ref;
            move || {
                animate_region(&card_ref);
                ctx.toggle_card(&id, false);
            }
        })
        .test_id(&format!("home-card-expand-{id}"));
    if has_idle {
        r = r.subtitle_with(move || {
            connection.with(|c| {
                let fallback = agent_word();
                let idle_count = super::model::idle_agent_count(c, &fallback);
                crate::plural!("%lld idle", idle_count as i64).into()
            })
        });
    }
    section()
        .variant(SectionVariant::Plain)
        .row(r)
        .into_element()
}

/// Non-list states under a card's head.
fn static_body_view(kind: CardBodyKind, connection: &Connection, ctx: &Ctx) -> AnyElement {
    let id = connection.id.clone();
    let name = connection.name.clone();
    let one = |r: crate::ui::row::Row| {
        section()
            .variant(SectionVariant::Plain)
            .row(r)
            .into_element()
    };
    match kind {
        CardBodyKind::None | CardBodyKind::Rows | CardBodyKind::Collapsed { .. } => {
            view().into_element()
        }
        CardBodyKind::Connecting { mux } => one(row(match mux {
            None => t!("Connecting…"),
            Some(Mux::Tmux) => t!("Connecting to tmux…"),
            Some(Mux::Herdr) => t!("Connecting to herdr…"),
        })
        .leading(spinner(SpinnerSize::Sm))
        .test_id(&format!("card-connecting-{name}"))),
        CardBodyKind::Disconnecting => one(row(t!("Disconnecting…"))
            .leading(spinner(SpinnerSize::Sm))
            .test_id(&format!("card-disconnecting-{name}"))),
        CardBodyKind::Reconnect {
            lost_at,
            reason,
            unreachable,
            leg,
        } => {
            // When it was lost, and why the last try failed (its reason in
            // the screen's words: the failure's detail is the session
            // layer's log line, never shown). A host that didn't answer is
            // said in full, on as many lines as it takes (B801).
            let now = ctx.now;
            let full = unreachable.is_some();
            let why = match &unreachable {
                Some(u) => Some(unreachable_words(u)),
                None => reason.and_then(reason_words),
            };
            // A failure on a jump host's leg says which first (F1).
            let why = match (why, leg) {
                (Some(why), Some(leg)) => Some(t!("Jump host “%@”: %@", arg1 = leg, arg2 = why)),
                (why, _) => why,
            };
            let mut r = row(t!("Reconnect"))
                .tone(RowTone::Primary)
                .leading(icon("arrow.clockwise").tone(Tone::Primary));
            r = match (lost_at, why) {
                (Some(at), why) => r.subtitle_with(move || {
                    let lost = lost_words(at, now.get());
                    match &why {
                        Some(why) => format!("{lost} · {why}").into(),
                        None => lost.into(),
                    }
                }),
                (None, Some(why)) => r.subtitle(why),
                (None, None) => r,
            };
            let local_network = unreachable.as_ref().is_some_and(|u| u.local_network);
            let r = if full { r.wrap_subtitle() } else { r };
            let reconnect = r
                .on_press(ctx.asking(Intent::Connect(id)))
                .test_id(&format!("card-dead-{name}"));
            if local_network {
                let open_settings = row(t!("Open Settings"))
                    .leading(icon("gear").tone(Tone::Muted))
                    .chevron()
                    .on_press(ctx.asking(Intent::OpenIosSettings))
                    .test_id(&format!("card-open-settings-{name}"));
                section()
                    .variant(SectionVariant::Plain)
                    .rows([reconnect, open_settings])
                    .into_element()
            } else {
                one(reconnect)
            }
        }
        CardBodyKind::EditConnection { reason } => {
            let symbol = match reason {
                FailureReason::Auth => "key",
                _ => "exclamationmark.triangle",
            };
            let mut r = row(t!("Edit Connection"))
                .tone(RowTone::Primary)
                .leading(icon(symbol).tone(Tone::Primary));
            if let Some(why) = reason_words(reason) {
                r = r.subtitle(why).wrap_subtitle();
            }
            one(r
                .on_press(ctx.asking(Intent::Edit(id)))
                .test_id(&format!("card-edit-{name}")))
        }
        CardBodyKind::RetryAttach => {
            let retry = row(t!("Retry connecting tmux"))
                .tone(RowTone::Primary)
                .leading(icon("arrow.clockwise").tone(Tone::Primary))
                .subtitle(t!("tmux isn't answering"))
                .on_press(ctx.asking(Intent::RetryAttach(id.clone())))
                .test_id(&format!("card-attach-stalled-retry-{name}"));
            let plain = row(t!("Open a plain shell"))
                .leading(icon("terminal").tone(Tone::Muted))
                .subtitle(t!("Bypass tmux for this session"))
                .chevron()
                .on_press(ctx.asking(Intent::OpenPlainShell(id)))
                .test_id(&format!("card-open-plain-shell-{name}"));
            section()
                .variant(SectionVariant::Plain)
                .rows([retry, plain])
                .into_element()
        }
        CardBodyKind::Mismatch(mismatch) => {
            let notice = mismatch.notice.clone();
            let mut b = banner(BannerTone::Warning, move || notice.clone().into())
                .icon("exclamationmark.triangle")
                .test_id(&format!("card-mismatch-{name}"));
            if mismatch.restart && !mismatch.restarting {
                b = b.action(t!("Restart server"), ctx.asking(Intent::RestartServer(id)));
            }
            view().w_full().p(px(12.0)).child(b).into_element()
        }
        CardBodyKind::OpenTerminal => one(row(t!("Open terminal"))
            .leading(icon("terminal").tone(Tone::Muted))
            .chevron()
            .on_press(ctx.asking(Intent::Enter(id)))
            .test_id(&format!("card-open-terminal-{name}"))),
    }
}

/// First-time agent notification consent surfaced inline on the host's Home
/// card so connecting in-place never silently misses push/status setup.
fn consent_strip(prompt: ConsentPrompt, name: &str, ctx: &Ctx) -> AnyElement {
    let id = prompt.connection;
    let message = if prompt.agents.is_empty() {
        t!("Enable agent notifications on this host?")
    } else {
        t!(
            "Enable agent notifications for %@?",
            arg1 = prompt.agents.join(", ")
        )
    };
    let actions = view()
        .w_full()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(
            button(t!("Enable"))
                .variant(Variant::Primary)
                .size(Size::Md)
                .on_press(ctx.asking(Intent::ConsentGrant(id.clone())))
                .test_id(&format!("card-consent-enable-{name}")),
        )
        .child(
            button(t!("Not Now"))
                .variant(Variant::Secondary)
                .size(Size::Md)
                .on_press(ctx.asking(Intent::ConsentDismiss(id.clone())))
                .test_id(&format!("card-consent-later-{name}")),
        )
        .child(
            button(t!("Don't Ask Again"))
                .variant(Variant::Ghost)
                .size(Size::Md)
                .on_press(ctx.asking(Intent::ConsentDecline(id)))
                .test_id(&format!("card-consent-decline-{name}")),
        );
    view()
        .w_full()
        .px(px(PADDING_X))
        .py(px(12.0))
        .gap(px(10.0))
        .bg(move || token("info-soft"))
        .test_id(&format!("card-consent-{name}"))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .child(icon("bell.badge.fill").size(IconSize::Sm).tone(Tone::Info))
                .child(
                    TextToken::Subhead
                        .apply(text(message))
                        .flex_1()
                        .min_w(px(0.0))
                        .text_color(move || token("foreground")),
                ),
        )
        .child(actions)
        .into_element()
}

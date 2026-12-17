//! The terminal's top bar (`TerminalScreen.topBar`, UI-DESIGN §6.3): the
//! leading button, the transport capsule, the breadcrumb.
//!
//! A system navigation bar's 44 pt (40 in iPad landscape) on the `chrome`
//! material, from the top of the screen down to its edge, a `border`
//! hairline under it. Its three pieces are one kind of capsule
//! ([`capsule`]: 36 pt tall, `chrome` under a `border-strong` hairline),
//! 8 pt apart on one center line, each as wide as what it shows: back (or
//! the iPad's sidebar toggle) a circle, an [`IconButton`]; the transport
//! capsule a status dot and `mosh` or `SSH`; the breadcrumb, hugging its
//! segments up to the room left (then they shrink), says `session › project › agent●`, named by
//! Home's rules ([`Crumbs::names`]), each segment a button, the agent's
//! segment amber while it waits on you. A segment opens its level
//! (`Intent::Crumb`): the host's quick list of that level (sessions,
//! windows, the window's panes), each ending in its New row. The bar has
//! no ＋ of its own. The colors are tokens: the page is light on a light
//! terminal theme ([`crate::screen::Params::terminal`]).

use std::time::Duration;

use nsh_core::prelude::*;

use super::{
    Crumb, Ctx, Intent, line,
    model::{Crumbs, LinkState, Mux, PillKind, Signal as AgentSignal},
};
use crate::{
    connection_form::JumpRoute,
    face::Design,
    ui::{
        button::{CAPSULE_PRESSED, IconButtonSize, IconVariant, icon_button},
        confirm::{ConfirmAction, ConfirmSheet},
        icon::{IconSize, Tone, icon},
        motion::Duration as Motion,
        status::{Status, status_dot},
        tokens::token,
    },
};

/// The bar's height below the status bar: a system bar's, iPad landscape's
/// trimmed one.
pub(crate) fn height(compact: bool) -> f32 {
    if compact { 40.0 } else { 44.0 }
}

/// The height of the back button, the capsule and the breadcrumb, within
/// the bar's row.
const PIECE: f32 = 36.0;

/// What sits on the right side of the top bar: optional background agent
/// radar pulse badge + the transport pill (without leaving any trailing gap
/// when no background agents are active).
fn trailing_actions(ctx: Ctx) -> AnyElement {
    view()
        .flex_row()
        .items_center()
        .flex_shrink_0()
        .child(radar_badge(ctx.clone()))
        .child(pill(ctx))
        .into_element()
}

/// Pulsing radar pill in the terminal bar whenever other panes or other
/// hosts have an agent needing attention or working.
fn radar_badge(ctx: Ctx) -> AnyElement {
    let counts = {
        let ctx = ctx.clone();
        computed(move || {
            ctx.chrome
                .with(|c| (c.other_attention_count, c.other_working))
        })
    };
    dynamic(move || {
        let (attention, working) = counts.get();
        if attention == 0 && working == 0 {
            return view().into_element();
        }
        let ctx = ctx.clone();
        untracked(move || {
            let is_attention = attention > 0;
            let count = if is_attention { attention } else { working };
            let bg_tok = if is_attention {
                "warning-soft"
            } else {
                "primary-soft"
            };
            let border_tok = if is_attention {
                "warning-text"
            } else {
                "primary-border"
            };
            let text_tok = if is_attention {
                "warning-text"
            } else {
                "primary-text"
            };
            let spoken = if is_attention {
                crate::plural!("%lld agent waiting", count as i64)
            } else {
                crate::plural!("%lld agent working", count as i64)
            };
            capsule(view())
                .mr(px(6.0))
                .min_w(px(44.0))
                .px(px(10.0))
                .justify_center()
                .gap(px(5.0))
                .bg(move || token(bg_tok))
                .border_color(move || token(border_tok))
                .flex_shrink_0()
                .hit_slop(EdgeInsets {
                    top: Points((TARGET - PIECE) / 2.0),
                    right: Points(0.0),
                    bottom: Points((TARGET - PIECE) / 2.0),
                    left: Points(0.0),
                })
                .role(AccessibilityRole::Button)
                .label(spoken)
                .hint(t!("Show all active agents"))
                .test_id("terminal-radar-badge")
                .active(|s| s.opacity(CAPSULE_PRESSED))
                .on_press(move || {
                    ctx.overview_scope.set(super::overview::Scope::Agents);
                    ctx.overview.set(true);
                })
                .child(if is_attention {
                    icon("bell.badge.fill")
                        .size(IconSize::Sm)
                        .tone(Tone::Warning)
                } else {
                    icon("sparkles").size(IconSize::Sm).tone(Tone::Primary)
                })
                .child(
                    line(
                        count.to_string(),
                        Design::Monospaced,
                        12.0,
                        FontWeight::SEMIBOLD,
                    )
                    .tabular_nums()
                    .text_color(move || token(text_tok)),
                )
                .into_element()
        })
    })
    .into_element()
}

/// The bar's capsule: [`PIECE`] tall, its words 12 pt in from its ends,
/// `chrome` under a `border-strong` hairline (back's circle, an
/// [`IconVariant::Capsule`] button, is drawn the same).
fn capsule(view: View) -> View {
    view.h(px(PIECE))
        .flex_row()
        .items_center()
        .px(px(12.0))
        .rounded_full()
        .border_curve(BorderCurve::Continuous)
        .bg(move || token("chrome-pill"))
        .border(px(0.5))
        .border_color(move || token("chrome-pill-border"))
}

/// The bar.
pub(crate) fn top_bar(ctx: Ctx) -> AnyElement {
    let compact = {
        let ctx = ctx.clone();
        computed(move || ctx.compact())
    };
    view()
        .relative()
        .w_full()
        .flex_shrink_0()
        .test_id("terminal-top-bar")
        // The `chrome` material, from the top of the screen.
        .backdrop_blur(px(24.0))
        .bg(move || token("chrome"))
        .child(
            view()
                .pt_safe_area()
                .pl(move || px(safe_area().left.0))
                .pr(move || px(safe_area().right.0))
                .child(
                    view()
                        .h(move || px(height(compact.get())))
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(16.0))
                        .child(leading_button(ctx.clone()))
                        .child(breadcrumb(ctx.clone()))
                        .child(trailing_actions(ctx.clone())),
                ),
        )
        // The hairline at the bar's bottom, over it.
        .child(
            view()
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .bottom(px(0.0))
                .h(px(0.5))
                .bg(move || token("border"))
                .pointer_events(PointerEvents::None),
        )
        .into_element()
}

/// A view that tells the host where it is.
trait Anchored {
    fn anchored(self, ctx: Ctx, name: &'static str, target: ElementRef) -> Self;
}

impl Anchored for View {
    fn anchored(self, ctx: Ctx, name: &'static str, target: ElementRef) -> View {
        anchored(self, ctx, name, target)
    }
}

/// `view` (carrying `target`), telling the host where it is (in the
/// surface's points) when it moves: what the host hangs a popover from.
/// The pill's place is kept for its own popover too.
fn anchored(view: View, ctx: Ctx, name: &'static str, target: ElementRef) -> View {
    let measure = move || {
        let ctx = ctx.clone();
        drop(spawn(async move {
            if let Some(m) = target.measure().await {
                if name == "pill" {
                    let bounds = Bounds {
                        origin: point(m.page.x, m.page.y),
                        size: m.frame.size,
                    };
                    if ctx.pill_rect.get_untracked() != Some(bounds) {
                        ctx.pill_rect.set(Some(bounds));
                    }
                }
                ctx.ask(Intent::Anchor {
                    name,
                    rect: [
                        m.page.x.0,
                        m.page.y.0,
                        m.frame.size.width.0,
                        m.frame.size.height.0,
                    ],
                });
            }
        }));
    };
    // The bar moves without the piece's own frame changing (the status bar
    // on a rotation): measured again then too.
    let again = measure.clone();
    effect(move || {
        let _ = (safe_area(), window());
        again();
    });
    view.element_ref(&target)
        .on_layout(move |_: &Bounds<Points>| measure())
}

/// Back, or the iPad's sidebar toggle: a circle of the capsules' height
/// ([`PIECE`]) on their surface, its symbol their words' size, its target
/// the system's 44 pt (the button's own slop). When another host has an
/// agent waiting (`other_attention`), an amber badge lights on the back
/// button and a long press opens the cross-host quick switcher.
fn leading_button(ctx: Ctx) -> AnyElement {
    let sidebar = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.sidebar))
    };
    let attention = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| !c.sidebar && c.other_attention))
    };
    dynamic(move || {
        let sidebar = sidebar.get();
        let ctx = ctx.clone();
        untracked(move || {
            let (symbol, label, id, intent) = if sidebar {
                (
                    "sidebar.leading",
                    t!("Toggle Sidebar"),
                    "terminal-sidebar",
                    Intent::Sidebar,
                )
            } else {
                ("chevron.left", t!("Back"), "terminal-back", Intent::Back)
            };
            let btn = icon_button(symbol, label)
                .variant(IconVariant::Capsule)
                .size(IconButtonSize::Chrome)
                .test_id(id)
                .on_press(ctx.asking(intent));
            let mut slot = view().relative().flex_shrink_0().child(btn);
            if !sidebar {
                slot = slot
                    .on_long_press(ctx.asking(Intent::SwitchHost))
                    .child(when(
                        move || attention.get(),
                        move || {
                            view()
                                .absolute()
                                .top(px(1.0))
                                .right(px(1.0))
                                .w(px(8.0))
                                .h(px(8.0))
                                .rounded_full()
                                .bg(move || token("warning"))
                                .border(px(1.5))
                                .border_color(move || token("chrome"))
                                .pointer_events(PointerEvents::None)
                                .accessibility_elements_hidden(true)
                                .test_id("terminal-back-attention")
                                .into_element()
                        },
                    ));
            }
            slot.into_element()
        })
    })
    .into_element()
}

// --- The transport capsule -------------------------------------------------

/// What the capsule says: the transport.
fn pill_word(kind: PillKind) -> &'static str {
    match kind {
        PillKind::Mosh | PillKind::MoshRoaming => "mosh",
        PillKind::Ssh => "SSH",
    }
}

/// The capsule's dot: the link's state, amber while mosh roams.
fn pill_status(kind: PillKind, state: LinkState) -> Status {
    match state {
        LinkState::Connecting | LinkState::Reconnecting => Status::Connecting,
        LinkState::Offline => Status::Offline,
        LinkState::Live if kind == PillKind::MoshRoaming => Status::Attention,
        LinkState::Live => Status::Live,
    }
}

/// How long a dropped state must stand before the capsule's word says so:
/// 500 ms lets transient handshakes stay calm while giving 0.5 s status
/// clarity on real stalls or drops.
const LABEL_DEBOUNCE: Duration = Duration::from_millis(500);

/// The transport capsule (`TransportPill`, StatusCapsule): the dot follows
/// the link at once; the word and surface tint distinguish live, roaming /
/// reconnecting, and offline within 500 ms. A press opens the unified
/// connection health card when enabled (or asks to switch SSH ⇄ mosh);
/// held, opens diagnostics.
fn pill(ctx: Ctx) -> AnyElement {
    let kind = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.pill))
    };
    let state = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.state))
    };
    // The state the word shows, lagging a drop by LABEL_DEBOUNCE.
    let shown = signal(LinkState::Live);
    let pending = stored(None::<Spawned<()>>);
    effect(move || {
        let state = state.get();
        if let Some(timer) = pending.replace(None) {
            timer.cancel();
        }
        match state {
            LinkState::Live | LinkState::Connecting => shown.set(state),
            LinkState::Reconnecting | LinkState::Offline => {
                pending.replace(Some(set_timeout(LABEL_DEBOUNCE, move || shown.set(state))));
            }
        }
    });
    let switching_to = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.switching_to))
    };
    let word = computed(move || {
        if let Some(target) = switching_to.get() {
            return format!("{}…", pill_word(target));
        }
        match shown.get() {
            LinkState::Offline => t!("offline"),
            LinkState::Reconnecting => t!("reconnecting"),
            _ => pill_word(kind.get()).to_owned(),
        }
    });
    let visual_state = computed(move || {
        if switching_to.get().is_some() {
            LinkState::Connecting
        } else {
            state.get()
        }
    });
    let mosh = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.mosh))
    };
    let health_card = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.health_card))
    };
    let dot = dynamic(move || {
        let status = pill_status(kind.get(), visual_state.get());
        untracked(move || {
            // The spinner takes 16 pt; a dot 8: one slot for both.
            view()
                .w(px(16.0))
                .h(px(16.0))
                .items_center()
                .justify_center()
                .child(status_dot(status))
                .into_element()
        })
    });
    capsule(view())
        .px(px(10.0))
        .bg(move || match (visual_state.get(), kind.get()) {
            (LinkState::Offline, _) => token("destructive-soft"),
            (LinkState::Reconnecting | LinkState::Connecting, _)
            | (LinkState::Live, PillKind::MoshRoaming) => token("warning-soft"),
            (LinkState::Live, _) => token("chrome-pill"),
        })
        .border_color(move || match (visual_state.get(), kind.get()) {
            (LinkState::Offline, _) => token("destructive-text"),
            (LinkState::Reconnecting | LinkState::Connecting, _)
            | (LinkState::Live, PillKind::MoshRoaming) => token("warning-text"),
            (LinkState::Live, _) => token("chrome-pill-border"),
        })
        .flex_shrink_0()
        .hit_slop(EdgeInsets {
            top: Points((TARGET - PIECE) / 2.0),
            right: Points(0.0),
            bottom: Points((TARGET - PIECE) / 2.0),
            left: Points(0.0),
        })
        .gap(px(6.0))
        .role(AccessibilityRole::Button)
        .label(move || word.get())
        .hint(move || {
            if health_card.get() {
                t!("Shows connection health and transport options")
            } else {
                t!("Double tap to switch between SSH and Mosh")
            }
        })
        .test_id("terminal-transport-switch")
        .anchored(ctx.clone(), "pill", ctx.pill)
        .active(|s| s.opacity(CAPSULE_PRESSED))
        .on_press({
            let ctx = ctx.clone();
            move || {
                if health_card.get_untracked() {
                    ctx.ask(Intent::Diagnostics);
                } else {
                    confirm_switch(&ctx);
                }
            }
        })
        .on_long_press({
            let ctx = ctx.clone();
            move || {
                if mosh.get_untracked() || health_card.get_untracked() {
                    ctx.ask(Intent::Diagnostics)
                }
            }
        })
        .child(dot)
        .child(
            line(
                move || word.get(),
                Design::Monospaced,
                13.0,
                FontWeight::NORMAL,
            )
            .text_color(move || match (visual_state.get(), kind.get()) {
                (LinkState::Offline, _) => token("destructive-text"),
                (LinkState::Reconnecting | LinkState::Connecting, _)
                | (LinkState::Live, PillKind::MoshRoaming) => token("warning-text"),
                (LinkState::Live, _) => token("foreground"),
            })
            .flex_shrink_0(),
        )
        .into_element()
}

/// Through a jump host over SSH, mosh asks how its UDP gets to the host:
/// straight there, or forwarded by the jump host. The pick is saved as the
/// connection's route and the session reconnects over mosh; the form's
/// MOSH section has the same choice (and the forwarding rule to copy).
///
/// `answered` runs once the sheet is answered (the jump-host notice goes
/// then: gone sooner, it would take the pending answer with it).
pub(crate) fn pick_udp_route(ctx: &Ctx, answered: impl FnOnce() + 'static) {
    let sheet = ConfirmSheet::new(t!("Use mosh over UDP?"), t!("Cancel"))
        .message(t!(
            "Pick how mosh's UDP gets to this host. You can change it later in the connection's settings, under MOSH."
        ))
        .symbol("antenna.radiowaves.left.and.right")
        .action(
            ConfirmAction::new(JumpRoute::Direct.id(), JumpRoute::Direct.title()).symbol("bolt"),
        )
        .action(
            ConfirmAction::new(JumpRoute::ViaJump.id(), JumpRoute::ViaJump.title())
                .symbol("arrow.triangle.branch"),
        );
    let ctx = ctx.clone();
    let answered = std::cell::RefCell::new(Some(answered));
    ctx.confirm.ask(sheet, move |choice| {
        if let Some(route) = choice.as_deref().and_then(JumpRoute::named) {
            ctx.ask(Intent::JumpRoute(route));
        }
        if let Some(done) = answered.borrow_mut().take() {
            done();
        }
    });
}

/// The banner's "Use SSH" through a jump host, mosh's UDP on a route of
/// its own: this time only (the banner's action, a one-shot reconnect), or
/// from now on (the route goes back to SSH, as the pill's switch does).
pub(crate) fn confirm_ssh_for_now_or_good(ctx: &Ctx) {
    let sheet = ConfirmSheet::new(t!("Use SSH?"), t!("Cancel"))
        .message(t!(
            "Reconnects this session over SSH, through the jump host."
        ))
        .symbol("arrow.left.arrow.right")
        .action(ConfirmAction::new("once", t!("This time only")).symbol("clock"))
        .action(ConfirmAction::new("always", t!("From now on")).symbol("checkmark.circle"));
    let ctx = ctx.clone();
    ctx.confirm
        .ask(sheet, move |choice| match choice.as_deref() {
            Some("once") => ctx.ask(Intent::BannerAction),
            Some("always") => ctx.ask(Intent::Transport),
            _ => {}
        });
}

/// The pill's question: switch to the other transport? A tap alone never reconnects.
pub(crate) fn confirm_switch(ctx: &Ctx) {
    // Behind a jump host there is nothing to switch to: say why, and leave
    // the saved protocol alone.
    if ctx.chrome.with_untracked(|c| c.jump) {
        pick_udp_route(ctx, || {});
        return;
    }
    let target = if ctx.chrome.with_untracked(|c| c.mosh) {
        "SSH"
    } else {
        "Mosh"
    };
    let sheet = ConfirmSheet::new(t!("Switch to %@?", arg1 = target), t!("Cancel"))
        .message(t!("Reconnects this session over %@.", arg1 = target))
        .symbol("arrow.left.arrow.right")
        .action(ConfirmAction::new("switch", t!("Switch")).symbol("arrow.triangle.2.circlepath"));
    let ctx = ctx.clone();
    ctx.confirm.ask(sheet, move |choice| {
        if choice.as_deref() == Some("switch") {
            ctx.ask(Intent::Transport);
        }
    });
}

// --- The breadcrumb ------------------------------------------------------------

/// The breadcrumb's capsule: `session › project › agent●`, or the
/// connection's identity while there is no tree. The remembered plan of a
/// connection coming back is dimmed and inert.
///
/// The capsule is as wide as its segments, not the bar's rest: a capsule
/// stretched past its last word read as an empty field. It sits in a slot
/// that takes the room left; when the segments need more than that, the
/// capsule stops at the slot's end and they shrink.
fn breadcrumb(ctx: Ctx) -> AnyElement {
    let crumbs = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.crumbs.clone()))
    };
    let retained = computed(move || crumbs.with(|c| c.as_ref().is_some_and(|c| !c.live)));
    // The session's name first, its icon alone only when the capsule with
    // the three full segments is wider than the slot. Both are measured
    // outside the capsule shown, so a squeezed (narrower) capsule never
    // decides it stays squeezed.
    let room = signal(0.0_f32);
    let natural = signal(0.0_f32);
    let squeezed = computed(move || natural.get() > room.get() + 0.5);
    let still = {
        let ctx = ctx.clone();
        computed(move || ctx.still())
    };
    // The capsule with the full segments, unseen, unbounded (the measuring
    // copy: the same boxes, no buttons).
    let measured = dynamic(move || {
        let crumbs = crumbs.get();
        untracked(move || match crumbs {
            Some(plan) => {
                let names = plan.names(&t!("agent"));
                capsule(view())
                    .px(px(0.0))
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .opacity(0.0)
                    .pointer_events(PointerEvents::None)
                    .accessibility_elements_hidden(true)
                    .on_layout(move |b: &Bounds<Points>| {
                        if (natural.get_untracked() - b.size.width.0).abs() > 0.25 {
                            natural.set(b.size.width.0);
                        }
                    })
                    .child(row(&plan, &names, true, None))
                    .into_element()
            }
            None => view().into_element(),
        })
    });
    let content = {
        let ctx = ctx.clone();
        dynamic(move || {
            let crumbs = crumbs.get();
            // Without a tree the capsule names the connection: its words
            // are read here, so a change redraws them.
            if crumbs.is_none() {
                ctx.chrome.with(|c| (c.user.len(), c.host.len(), c.mux));
            }
            let ctx = ctx.clone();
            untracked(move || match crumbs {
                Some(plan) => {
                    let names = plan.names(&t!("agent"));
                    dynamic(move || {
                        let squeeze = plan.squeezable && squeezed.get();
                        let (plan, names, ctx) = (plan.clone(), names.clone(), ctx.clone());
                        untracked(move || row(&plan, &names, !squeeze, Some(ctx)))
                    })
                    .into_element()
                }
                None => identity(&ctx),
            })
        })
    };
    let shown = capsule(view())
        .px(px(0.0))
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .relative()
        // No clip: the segments' targets reach past the capsule's top and
        // bottom (a view that clips hands its children no touch outside
        // it); the words truncate inside it on their own.
        .test_id("terminal-breadcrumb")
        .anchored(ctx.clone(), "breadcrumb", element_ref())
        .child(
            view()
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .flex_row()
                .items_center()
                .opacity(move || if retained.get() { 0.45_f32 } else { 1.0 })
                .transition_opacity()
                // At once through a protocol switch (nothing moves then).
                .duration(move || if still.get() { 0.0 } else { Motion::Base.ms() })
                .disabled(move || retained.get())
                .child(content),
        );
    // The room left in the bar, the capsule centered between back and pill.
    view()
        .flex_1()
        .min_w(px(0.0))
        .relative()
        .flex_row()
        .items_center()
        .justify_center()
        .on_layout(move |b: &Bounds<Points>| {
            if (room.get_untracked() - b.size.width.0).abs() > 0.25 {
                room.set(b.size.width.0);
            }
        })
        .child(measured)
        .child(shown)
        .into_element()
}

/// A breadcrumb segment's target, at least: the system's 44 pt square.
const TARGET: f32 = 44.0;
/// The room between a segment and a `›`.
const GAP: f32 = 6.0;

/// A segment's box: its target. Horizontal padding inside each segment supplies
/// `GAP + separator/2` toward each adjacent `›` and the capsule's `12 pt` outer
/// padding on the ends, while `.min_w(TARGET)` ensures even narrow segments meet
/// the 44 pt hit target without negative horizontal margins (which would make Taffy
/// reserve trailing slack inside the capsule). When `has_left_sep` is true, the
/// leading `›` is positioned across the left seam at `-separator / 2` so it
/// occupies zero flex width without needing a zero-width view wrapper.
fn segment_box(
    content: AnyElement,
    separator_width: Signal<f32>,
    shrink: f32,
    has_left_sep: bool,
    has_right_sep: bool,
) -> View {
    const CAPSULE_PAD: f32 = 12.0;
    let reach_l = move || {
        if has_left_sep {
            GAP + separator_width.get() / 2.0
        } else {
            CAPSULE_PAD
        }
    };
    let reach_r = move || {
        if has_right_sep {
            GAP + separator_width.get() / 2.0
        } else {
            CAPSULE_PAD
        }
    };
    let mut box_view = view()
        .relative()
        .flex_shrink(shrink)
        .min_w(px(TARGET))
        .flex_row()
        .items_center()
        .justify_center()
        .h(px(TARGET))
        .pl(move || px(reach_l()))
        .pr(move || px(reach_r()))
        .my(px(-(TARGET - PIECE) / 2.0))
        .child(view().min_w(px(0.0)).flex_shrink(1.0).child(content));
    if has_left_sep {
        box_view = box_view.child(
            view()
                .absolute()
                .left(move || px(-separator_width.get() / 2.0))
                .top(px(0.0))
                .bottom(px(0.0))
                .flex_row()
                .items_center()
                .pointer_events(PointerEvents::None)
                .accessibility_elements_hidden(true)
                .child(separator(Some(separator_width))),
        );
    }
    box_view
}

/// The segments in a row; `named`: the session segment spells its name
/// (else its icon alone). With `ctx`, the segments are buttons (the
/// measuring copy has none, but the same boxes, so it measures what
/// shows).
fn row(plan: &Crumbs, names: &super::model::Names, named: bool, ctx: Option<Ctx>) -> AnyElement {
    // The remembered plan's segments are inert: the controller they would
    // navigate is being rebuilt.
    let live = plan.live;
    // A `›`'s width, seeded from metrics and refined on layout so pass 1 never
    // over-expands `min_w(TARGET)` before `separator` measures.
    let separator_width = signal(measure_text("400 15px system-ui", "›").0.max(5.0));
    let has_pane = names.pane.is_some();
    // The session and the window give up room first; the pane, the name
    // that matters most, last. Its factor is 1, not a fraction: a lone
    // item still shrinking with a factor under 1 takes only that fraction
    // of what is short (CSS's rule), and the pane ran past the capsule.
    let button = |crumb: Crumb, label: String, content: AnyElement| -> AnyElement {
        let shrink = if crumb == Crumb::Pane { 1.0 } else { 1000.0 };
        let (left_sep, right_sep) = match crumb {
            Crumb::Session => (false, true),
            Crumb::Window => (true, has_pane),
            Crumb::Pane => (true, false),
        };
        let target = segment_box(content, separator_width, shrink, left_sep, right_sep);
        match &ctx {
            Some(ctx) => {
                let target = target
                    .role(AccessibilityRole::Button)
                    .label(label)
                    .test_id(match crumb {
                        Crumb::Session => "terminal-crumb-session",
                        Crumb::Window => "terminal-crumb-window",
                        Crumb::Pane => "terminal-crumb-pane",
                    })
                    .disabled(!live)
                    .active(|s| s.opacity(0.5));
                let ctx = ctx.clone();
                target
                    .on_press(move || {
                        if live {
                            press_segment(&ctx, crumb)
                        }
                    })
                    .into_element()
            }
            None => target.into_element(),
        }
    };
    let mut session_content = view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_w(px(0.0))
        .flex_shrink(if named { 1.0 } else { 0.0 })
        .child(
            icon(icon_name(&plan.session_icon))
                .size(IconSize::Sm)
                .tone(Tone::Muted),
        );
    if named {
        session_content = session_content.child(segment_text(names.session.clone(), "foreground"));
    }
    let session = button(
        Crumb::Session,
        names.session.clone(),
        session_content.into_element(),
    );
    // A window told by its number (its name would say the session's again,
    // B650, or it has none): the window's symbol before it, the
    // multiplexer's word for screen readers ("Tab 1").
    let window = if names.project_numbered {
        let word = super::picker::Vocab::of(match plan.tree.as_ref().map(|t| t.mux) {
            Some(crate::home::model::Mux::Herdr) => super::model::Mux::Herdr,
            _ => super::model::Mux::Tmux,
        })
        .window;
        button(
            Crumb::Window,
            format!("{word} {}", names.project),
            view()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .min_w(px(0.0))
                .test_id("terminal-crumb-window-number")
                .child(
                    icon(icon_name(&plan.window_icon))
                        .size(IconSize::Sm)
                        .tone(Tone::Muted),
                )
                .child(segment_text(names.project.clone(), "foreground"))
                .into_element(),
        )
    } else {
        button(
            Crumb::Window,
            names.project.clone(),
            segment_text(names.project.clone(), "foreground").into_element(),
        )
    };
    // As wide as its segments, or as the capsule's room when they need
    // more: then they shrink (the measuring copy, unbounded, never does).
    let mut row = view()
        .flex_row()
        .items_center()
        .gap(px(0.0))
        .min_w(px(0.0))
        .flex_shrink(1.0)
        .child(session)
        .child(window);
    if let Some(pane) = &names.pane {
        let label = names.pane_label.clone().unwrap_or_else(|| pane.clone());
        row = row.child(button(Crumb::Pane, label, agent_segment(pane, plan.signal)));
    }
    row.into_element()
}

/// A segment's press: the host's quick picker of its level, hung from the
/// breadcrumb: the sessions (herdr: workspaces), the windows (herdr: tabs)
/// or the window's panes, the current one ticked, each list ending in its
/// "＋ New…" row (New pane splits the window).
fn press_segment(ctx: &Ctx, crumb: Crumb) {
    ctx.ask(Intent::Crumb(crumb));
}

/// The multiplexer's symbol, as the `ui` layer's icons take it (a
/// `'static` name: the vocabulary's few).
fn icon_name(name: &str) -> &'static str {
    match name {
        "square.stack.3d.up" => "square.stack.3d.up",
        "macwindow" => "macwindow",
        "rectangle.grid.2x2" => "rectangle.grid.2x2",
        "square.on.square" => "square.on.square",
        _ => "square.stack.3d.up",
    }
}

/// A segment's words: `text-subhead`, one line, truncating.
fn segment_text(words: String, color: &'static str) -> Text {
    line(words, Design::Default, 15.0, FontWeight::NORMAL)
        .truncate()
        .min_w(px(0.0))
        .flex_shrink(1.0)
        .text_color(move || token(color))
}

/// The agent's segment: its name and its state's dot; amber while the
/// agent waits on you (`warning-soft` under `warning-text`), the change
/// a `base` color transition.
fn agent_segment(name: &str, signal: Option<AgentSignal>) -> AnyElement {
    let waiting = signal == Some(AgentSignal::Attention);
    let mut segment = view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_w(px(0.0))
        // Narrower than its words when its box is: the name truncates.
        .flex_shrink(1.0)
        .h(px(24.0))
        .px(px(if waiting { 8.0 } else { 0.0 }))
        .rounded_full()
        .border_curve(BorderCurve::Continuous)
        .bg(move || {
            if waiting {
                token("warning-soft")
            } else {
                AdaptiveColor::TRANSPARENT
            }
        })
        .transition_colors()
        .duration(Motion::Base.ms())
        .child(
            segment_text(
                name.to_owned(),
                if waiting {
                    "warning-text"
                } else {
                    "foreground"
                },
            )
            .font_weight(FontWeight::MEDIUM),
        );
    if let Some(signal) = signal {
        segment = segment.child(status_dot(match signal {
            AgentSignal::Attention => Status::Attention,
            AgentSignal::Working => Status::Working,
            AgentSignal::Done => Status::Done,
        }));
    }
    segment.into_element()
}

/// `›` between segments: under the targets of the segments either side
/// of it, which split it at its middle; its width goes to `width`, for
/// the breadcrumb's targets (the connection's identity has none).
fn separator(width: Option<Signal<f32>>) -> AnyElement {
    let mut mark = view()
        .flex_shrink_0()
        .pointer_events(PointerEvents::None)
        .accessibility_elements_hidden(true);
    if let Some(width) = width {
        mark = mark.on_layout(move |b: &Bounds<Points>| {
            if (width.get_untracked() - b.size.width.0).abs() > 0.25 {
                width.set(b.size.width.0);
            }
        });
    }
    mark.child(
        line("›", Design::Default, 15.0, FontWeight::NORMAL)
            .text_color(move || token("subtle-foreground")),
    )
    .into_element()
}

/// No tree to show (mosh, plain SSH, herdr before its tree): the
/// connection's identity, and the multiplexer inside it.
fn identity(ctx: &Ctx) -> AnyElement {
    let (user, host, mux) = ctx
        .chrome
        .with_untracked(|c| (c.user.clone(), c.host.clone(), c.mux));
    let mut row = view()
        .px(px(12.0))
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            line(
                format!("{user}@{host}"),
                Design::Monospaced,
                13.0,
                FontWeight::NORMAL,
            )
            .truncate()
            .min_w(px(0.0))
            .flex_shrink(1.0)
            .text_color(move || token("muted-foreground")),
        );
    if mux != Mux::None {
        row = row.child(separator(None)).child(
            line(mux.label(), Design::Monospaced, 13.0, FontWeight::NORMAL)
                .flex_shrink_0()
                .text_color(move || token("foreground")),
        );
    }
    row.into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pill's dot (what `TransportConnState.transientTint` pinned for
    /// the SwiftUI pill, gone in D8): offline, with nothing being attempted,
    /// is its own state and no other borrows it; connecting and
    /// reconnecting are both an attempt; live is the transport's own, amber
    /// only while mosh roams.
    #[test]
    fn the_pills_dot_says_offline_only_when_nothing_is_attempted() {
        for kind in [PillKind::Ssh, PillKind::Mosh, PillKind::MoshRoaming] {
            assert_eq!(pill_status(kind, LinkState::Offline), Status::Offline);
            for attempt in [LinkState::Connecting, LinkState::Reconnecting] {
                assert_eq!(pill_status(kind, attempt), Status::Connecting);
            }
        }
        assert_eq!(pill_status(PillKind::Ssh, LinkState::Live), Status::Live);
        assert_eq!(pill_status(PillKind::Mosh, LinkState::Live), Status::Live);
        assert_eq!(
            pill_status(PillKind::MoshRoaming, LinkState::Live),
            Status::Attention
        );
    }
}

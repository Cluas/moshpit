//! mosh's live counters (`MoshDiagnosticsView`), in a popover hung from
//! the transport pill while the host shows them (the pill held, over
//! mosh): what came in, what was applied, what went out and whether the
//! server acknowledged it, and a button that has the server repaint from
//! blank. It is meant to be screenshotted and sent back, so its counter
//! names stay as they are in every language.
//!
//! The popover is drawn here (NSH's overlays place it under the pill and
//! keep it on screen), in UIKit's shape: a rounded box on the popover's
//! material with its arrow at the pill's middle, fading in and out. A
//! press anywhere outside it closes it and goes no further, as a popover's
//! does.

use std::time::Duration;

use nsh_core::{color::Hsla, prelude::*};

use super::{
    Ctx, Intent,
    model::{Counters, Diagnostics, LinkState, PillKind},
};
use crate::{
    face::Design,
    ui::{
        icon::{IconSize, Tone, icon},
        status::{Status, status_dot},
        tokens::{apply_shadow_lg, number, token},
        typography::TextToken,
    },
};

/// UIKit's popover: its corner radius, its arrow's height and base, the
/// room it keeps from the screen's edges, and its fade.
const RADIUS: f32 = 14.0;
const ARROW_HEIGHT: f32 = 10.0;
const ARROW_BASE: f32 = 24.0;
const MARGIN: f32 = 16.0;
const FADE: Duration = Duration::from_millis(200);
/// The popover's background: the `popover` surface, in the appearance
/// the screen draws (UIKit's popover was #1C1C1E over a dark terminal).
fn material() -> AdaptiveColor {
    token("popover")
}

/// The popover, while the host shows it.
pub(crate) fn popover(ctx: Ctx) -> AnyElement {
    let shown = {
        let ctx = ctx.clone();
        computed(move || ctx.diagnostics.with(|d| d.shown))
    };
    // It stays while it fades out.
    let present = signal(false);
    let opacity = animated_value(0.0);
    let pending = stored(None::<Spawned<()>>);
    effect(move || {
        let shown = shown.get();
        if let Some(timer) = pending.replace(None) {
            timer.cancel();
        }
        if shown {
            present.set(true);
            drop(
                Animation::timing(
                    &opacity,
                    1.0,
                    Timing::new(FADE.as_millis() as f32, Easing::EaseOut),
                )
                .start(),
            );
        } else if present.get_untracked() {
            drop(
                Animation::timing(
                    &opacity,
                    0.0,
                    Timing::new(FADE.as_millis() as f32, Easing::EaseIn),
                )
                .start(),
            );
            pending.replace(Some(set_timeout(FADE, move || present.set(false))));
        }
    });
    when(
        move || present.get(),
        move || shown_popover(ctx.clone(), shown, opacity),
    )
    .into_element()
}

fn shown_popover(ctx: Ctx, shown: Memo<bool>, opacity: AnimatedValue) -> AnyElement {
    let dismiss = {
        let ctx = ctx.clone();
        move || {
            if shown.get_untracked() {
                ctx.ask(Intent::DiagnosticsDismiss);
            }
        }
    };
    // Where the box went: its arrow points at the pill's middle.
    let placed = signal(None::<Bounds<Points>>);
    let arrow_x = {
        let ctx = ctx.clone();
        computed(move || {
            let (Some(pill), Some(placed)) = (ctx.pill_rect.get(), placed.get()) else {
                return 0.0;
            };
            let middle = pill.origin.x.0 + pill.size.width.0 / 2.0;
            (middle - placed.origin.x.0 - ARROW_BASE / 2.0).clamp(
                RADIUS,
                (placed.size.width.0 - RADIUS - ARROW_BASE).max(RADIUS),
            )
        })
    };
    let diag = {
        let ctx = ctx.clone();
        computed(move || ctx.diagnostics.get())
    };
    let details_open = signal(false);
    let content = {
        let ctx = ctx.clone();
        dynamic(move || {
            let diag = diag.get();
            let ctx = ctx.clone();
            untracked(move || body(diag, details_open, ctx))
        })
    };
    view()
        .absolute()
        .inset_0()
        .child(
            // Takes the press outside the popover: it closes the popover
            // and reaches nothing under it, softening high-contrast terminal glyphs.
            view()
                .absolute()
                .inset_0()
                .bg(move || token("scrim").map(|c| Hsla { a: c.a * 0.55, ..c }))
                .bind_opacity(&opacity)
                .accessibility_elements_hidden(true)
                .on_press(dismiss.clone()),
        )
        .child(
            overlay()
                .anchor(&ctx.pill)
                .placement(Placement::Bottom)
                .align(Align::End)
                .margin(px(MARGIN))
                .on_position(move |p: &OverlayPosition| {
                    if placed.get_untracked() != Some(p.bounds) {
                        placed.set(Some(p.bounds));
                    }
                })
                .on_cancel(dismiss)
                .bind_opacity(&opacity)
                .test_id("mosh-diagnostics-overlay")
                .child(
                    view().child(arrow(arrow_x)).child(apply_shadow_lg(
                        view()
                            .rounded(px(RADIUS))
                            .border_curve(BorderCurve::Continuous)
                            .child(
                                view()
                                    .rounded(px(RADIUS))
                                    .border_curve(BorderCurve::Continuous)
                                    .overflow_hidden()
                                    .bg(material)
                                    .border(px(0.5))
                                    .border_color(move || token("chrome-pill-border"))
                                    .child(content),
                            ),
                    )),
                ),
        )
        .into_element()
}

/// The arrow over the box, at `x`: a square turned a quarter, its lower
/// half hidden under the box.
fn arrow(x: Memo<f32>) -> AnyElement {
    let side = ARROW_BASE / std::f32::consts::SQRT_2;
    view()
        .h(px(ARROW_HEIGHT))
        .w_full()
        .overflow_hidden()
        .child(
            view()
                .absolute()
                .left(move || px(x.get() + (ARROW_BASE - side) / 2.0))
                .top(px(ARROW_HEIGHT - side / 2.0))
                .w(px(side))
                .h(px(side))
                .rounded(px(3.0))
                .bg(material)
                .rotate(deg(45.0)),
        )
        .into_element()
}

/// A counter's row: its name muted, its value in bold, in `value_color`
/// (a token's name).
fn row(label: &str, value: String, value_color: &'static str) -> AnyElement {
    view()
        .flex_row()
        .items_center()
        .child(mono(
            label.to_owned(),
            FontWeight::NORMAL,
            "muted-foreground",
        ))
        .child(view().flex_1().min_w(px(20.0)))
        .child(mono(value, FontWeight::BOLD, value_color).tabular_nums())
        .into_element()
}

/// `Face.mono(12)` at `weight` in the token `color`.
fn mono(content: String, weight: FontWeight, color: &'static str) -> Text {
    super::line(content, Design::Monospaced, 12.0, weight).text_color(move || token(color))
}

/// Plain-language health summary for the connection card.
fn health_summary(diag: &Diagnostics) -> (Status, String, Option<String>) {
    let proto = if diag.mosh { "Mosh" } else { "SSH" };
    match diag.state {
        LinkState::Live if diag.pill == PillKind::MoshRoaming => (
            Status::Attention,
            t!("Network changed"),
            Some(match diag.srtt {
                Some(ms) => t!(
                    "Mosh is roaming to a new path · %lld ms",
                    arg1 = ms.to_string()
                ),
                None => t!("Mosh is roaming to a new network path."),
            }),
        ),
        LinkState::Live => (
            Status::Live,
            match diag.srtt {
                Some(ms) => t!(
                    "Connected via %@ · %lld ms",
                    arg1 = proto,
                    arg2 = ms.to_string()
                ),
                None => t!("Connected via %@", arg1 = proto),
            },
            None,
        ),
        LinkState::Connecting => (
            Status::Connecting,
            t!("Connecting via %@…", arg1 = proto),
            None,
        ),
        LinkState::Reconnecting => (
            Status::Connecting,
            t!("Reconnecting…"),
            Some(t!("Keeping your last screen while the link recovers.")),
        ),
        LinkState::Offline => (
            Status::Offline,
            t!("Connection offline"),
            Some(t!("Reconnect manually or switch transport below.")),
        ),
    }
}

/// The unified connection health & actions card, with raw mosh counters
/// folded under a disclosure toggle in health-card mode (and expanded by
/// default in legacy counters-only diagnostics mode).
fn body(diag: Diagnostics, details_open: Signal<bool>, ctx: Ctx) -> AnyElement {
    let health_mode = diag.can_reconnect || diag.can_switch || diag.can_setup;
    let mut column = view().min_w(px(248.0)).max_w(px(320.0));

    if health_mode {
        let (status, headline, detail) = health_summary(&diag);
        let endpoint = host_endpoint(&ctx);
        let mut header = view()
            .gap(px(6.0))
            .px(px(14.0))
            .pt(px(14.0))
            .pb(px(12.0))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(status_dot(status))
                    .child(
                        TextToken::Subhead
                            .apply(text(headline))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(move || token("foreground"))
                            .flex_shrink(1.0),
                    ),
            );
        if let Some(endpoint) = endpoint {
            header = header.child(
                TextToken::MonoCaption
                    .apply(text(endpoint))
                    .text_color(move || token("muted-foreground")),
            );
        }
        header = header.child(telemetry_matrix(&diag));
        if let Some(detail) = detail {
            header = header.child(
                TextToken::Caption
                    .apply(text(detail))
                    .text_color(move || token("muted-foreground")),
            );
        }
        column = column.child(header).child(divider());

        let mut actions = view().py(px(4.0));
        if diag.can_reconnect {
            let ctx = ctx.clone();
            actions = actions.child(menu_row(
                "arrow.clockwise",
                t!("Reconnect now"),
                diag.state == LinkState::Offline,
                false,
                "health-reconnect",
                move || {
                    ctx.ask(Intent::DiagnosticsDismiss);
                    ctx.ask(Intent::Reconnect);
                },
            ));
        }
        if diag.can_switch {
            let ctx = ctx.clone();
            let switch_label = if diag.mosh {
                t!("Switch to SSH")
            } else {
                t!("Switch to Mosh")
            };
            actions = actions.child(menu_row(
                "arrow.left.arrow.right",
                switch_label,
                false,
                false,
                "health-switch-transport",
                move || {
                    ctx.ask(Intent::DiagnosticsDismiss);
                    super::bar::confirm_switch(&ctx);
                },
            ));
        }
        if diag.mosh {
            actions = actions.child(repaint_row(ctx.clone()));
        }
        column = column.child(actions);

        if diag.can_setup {
            let ctx = ctx.clone();
            column = column
                .child(divider())
                .child(view().py(px(4.0)).child(menu_row(
                    "slider.horizontal.3",
                    t!("Host setup"),
                    false,
                    true,
                    "health-host-setup",
                    move || {
                        ctx.ask(Intent::DiagnosticsDismiss);
                        ctx.ask(Intent::HostSetup);
                    },
                )));
        }

        if diag.mosh {
            let counters = diag.counters.clone();
            column = column
                .child(divider())
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .min_h(px(44.0))
                        .px(px(14.0))
                        .role(AccessibilityRole::Button)
                        .test_id("mosh-diagnostics-toggle")
                        .active(|s| s.opacity(0.6))
                        .on_press(move || details_open.update(|v| *v = !*v))
                        .child(
                            super::line(
                                t!("MOSH DIAGNOSTICS"),
                                Design::Monospaced,
                                10.0,
                                FontWeight::BOLD,
                            )
                            .letter_spacing(px(0.6))
                            .text_color(move || token("muted-foreground")),
                        )
                        .child(view().flex_1())
                        .child(dynamic(move || {
                            let open = details_open.get();
                            untracked(move || {
                                icon(if open { "chevron.up" } else { "chevron.down" })
                                    .size(IconSize::Sm)
                                    .tone(Tone::Muted)
                                    .into_element()
                            })
                        })),
                )
                .child(when(
                    move || details_open.get(),
                    move || counters_rows(counters.clone(), false),
                ));
        }
        return column.into_element();
    }

    column
        .child(counters_rows(diag.counters, true))
        .child(divider())
        .child(view().py(px(4.0)).child(repaint_row(ctx)))
        .into_element()
}

fn divider() -> AnyElement {
    view()
        .h(px(0.5))
        .w_full()
        .bg(move || token("border"))
        .accessibility_elements_hidden(true)
        .into_element()
}

fn host_endpoint(ctx: &Ctx) -> Option<String> {
    let (host, port) = ctx.chrome.with_untracked(|c| (c.host.clone(), c.port));
    if host.is_empty() {
        None
    } else if port == 22 || port == 0 {
        Some(host)
    } else {
        Some(format!("{host}:{port}"))
    }
}

fn telemetry_matrix(diag: &Diagnostics) -> AnyElement {
    let rtt = diag
        .srtt
        .map_or_else(|| "—".to_owned(), |ms| format!("{ms} ms"));
    let uptime = diag.connected_at.map_or_else(
        || "—".to_owned(),
        |started| {
            let now = super::switcher::unix_now().max(0.0) as u64;
            let elapsed = now.saturating_sub(started);
            if elapsed < 60 {
                format!("{elapsed}s")
            } else if elapsed < 3600 {
                format!("{}m", elapsed / 60)
            } else {
                format!("{}h {}m", elapsed / 3600, (elapsed % 3600) / 60)
            }
        },
    );
    let mode = match diag.pill {
        PillKind::MoshRoaming => "mosh roam",
        PillKind::Mosh => "mosh",
        PillKind::Ssh => {
            if diag.mosh {
                "mosh"
            } else {
                "SSH"
            }
        }
    }
    .to_owned();

    let cell = |label: String, value: String| {
        view()
            .flex_1()
            .min_w(px(0.0))
            .gap(px(2.0))
            .child(
                TextToken::Caption
                    .apply(text(label))
                    .text_color(move || token("subtle-foreground")),
            )
            .child(
                TextToken::MonoCaption
                    .apply(text(value))
                    .tabular_nums()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || token("foreground")),
            )
    };

    view()
        .w_full()
        .flex_row()
        .items_start()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(number("radius-sm")))
        .border_curve(BorderCurve::Continuous)
        .bg(move || token("surface-recessed"))
        .border(px(0.5))
        .border_color(move || token("border"))
        .child(cell(t!("RTT"), rtt))
        .child(cell(t!("UPTIME"), uptime))
        .child(cell(t!("MODE"), mode))
        .into_element()
}

fn menu_row(
    symbol: &'static str,
    label: String,
    accented: bool,
    trailing_chevron: bool,
    test_id: &'static str,
    on_press: impl Fn() + 'static,
) -> AnyElement {
    let icon_tone = if accented {
        Tone::Primary
    } else if trailing_chevron {
        Tone::Muted
    } else {
        Tone::Foreground
    };
    let text_tone = if accented { "primary" } else { "foreground" };
    let mut r = view()
        .w_full()
        .min_h(px(44.0))
        .px(px(14.0))
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .role(AccessibilityRole::Button)
        .label(label.clone())
        .test_id(test_id)
        .active(|s| s.bg(move || token("accent")))
        .on_press(move |_: &PressEvent| on_press())
        .child(icon(symbol).size(IconSize::Sm).tone(icon_tone))
        .child(
            super::line(label, Design::Default, 15.0, FontWeight::MEDIUM)
                .text_color(move || token(text_tone))
                .flex_1(),
        );
    if trailing_chevron {
        r = r.child(icon("chevron.right").size(IconSize::Sm).tone(Tone::Muted));
    }
    r.into_element()
}

/// The raw mosh counters list; `with_header` includes the top "MOSH DIAGNOSTICS"
/// title used by legacy counter popovers.
fn counters_rows(counters: Option<Counters>, with_header: bool) -> AnyElement {
    let mut rows = view()
        .gap(px(6.0))
        .px(px(14.0))
        .pt(px(if with_header { 14.0 } else { 0.0 }))
        .pb(px(14.0));
    if with_header {
        rows = rows.child(
            super::line(
                t!("MOSH DIAGNOSTICS"),
                Design::Monospaced,
                10.0,
                FontWeight::BOLD,
            )
            .letter_spacing(px(0.6))
            .text_color(move || token("muted-foreground")),
        );
    }
    match counters {
        Some(c) => {
            for (label, value) in [
                ("datagrams", c.datagrams),
                ("applied", c.applied),
                ("parse fails", c.parse_fails),
                ("gaps", c.gaps),
                ("sent", c.sent),
                ("user", c.user),
                ("acked", c.acked),
            ] {
                rows = rows.child(row(label, value.to_string(), "foreground"));
            }
            let ready = c.channel == "ready";
            rows = rows.child(row(
                "channel",
                c.channel,
                if ready { "foreground" } else { "warning-text" },
            ));
            if c.held {
                rows = rows.child(mono(
                    t!("input held until the server answers"),
                    FontWeight::BOLD,
                    "warning-text",
                ));
            }
        }
        None => {
            rows = rows.child(mono(
                t!("No datagrams yet."),
                FontWeight::NORMAL,
                "foreground",
            ));
        }
    }
    rows.into_element()
}

/// Repaint screen: the server rediffs from blank (a complete redraw), at 44 pt.
fn repaint_row(ctx: Ctx) -> AnyElement {
    menu_row(
        "sparkles",
        t!("Repaint screen"),
        false,
        false,
        "mosh-diagnostics-repaint",
        ctx.asking(Intent::Repaint),
    )
}

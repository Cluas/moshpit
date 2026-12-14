//! What lies over the pane under the top bar (UI-DESIGN §6.3's 横幅区 and
//! 多路复用器提示) and at the pane's foot (the chip that opens a link just
//! copied in the terminal), on the `ui` layer's [`Banner`] and the toast's
//! surface.
//!
//! - One banner at a time, 8 pt under the top bar, 16 pt in from the
//!   sides: mosh's dead return path (`warning`), roaming (`info`), a
//!   degraded session (`warning`) — whichever the host posts in its one
//!   slot. A new kind replaces the one up at once; the last one fades out
//!   where it is. The terminal stays usable behind it.
//! - The multiplexer's notice under it (`info`): a failed command's words,
//!   or herdr's about its pane ("This pane is open on another device",
//!   with "Open here"), with the remedy the person may take — never taken
//!   for them.
//! - The link chip, 8 pt above the shortcut bar, in a toast's form, for as
//!   long as the host shows it (it times it).

use std::time::Duration as Timer;

use nsh_core::{color::Hsla, prelude::*};

use super::{
    Ctx, Intent,
    cover::chrome_text,
    model::{Banner as BannerModel, Missing, Notice},
};
use crate::connection_form::JumpRoute;
use crate::ui::{
    button::{IconButtonSize, IconVariant, Size, Variant, button, icon_button},
    icon::{IconSize, Tone, icon},
    motion::{Duration, ENTER, LEAVE, distance},
    notice::{BannerTone, banner},
    tokens::{apply_shadow_lg, number, token},
    typography::TextToken,
};

/// How far under the top bar the banner area starts.
const UNDER_BAR: f32 = 8.0;
/// Full-width frosted shelf height holding the Ping-Pong return pill.
const RETURN_SHELF_H: f32 = 56.0;
/// How far above the shortcut bar the link chip sits.
const ABOVE_BAR: f32 = 8.0;

/// A banner's kind: what decides which banner is up (its words may
/// change under it, as the round trip does while roaming).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    ReturnPath,
    Roam,
    Degrade(Missing),
    /// A degrade whose package is being installed: nothing to ask, the
    /// host reconnects when it is in.
    Installing,
}

impl Kind {
    pub(crate) fn of(banner: &BannerModel) -> Kind {
        match banner {
            BannerModel::ReturnPath { .. } => Kind::ReturnPath,
            BannerModel::Roam { .. } => Kind::Roam,
            BannerModel::Degrade {
                installing: true, ..
            } => Kind::Installing,
            BannerModel::Degrade { missing, .. } => Kind::Degrade(*missing),
        }
    }
}

/// What `kind`'s banner says; `srtt`: the smoothed round trip a roam
/// banner reads in small words after its sentence; `typed`: what was typed
/// waits for mosh-server (B854), which the return path's banner says.
pub(crate) fn banner_words(
    kind: Kind,
    srtt: Option<f64>,
    typed: bool,
    route: Option<JumpRoute>,
    ports: &str,
) -> String {
    match kind {
        Kind::ReturnPath => {
            let said = if typed {
                t!(
                    "No UDP reply from mosh-server. What you've typed will be sent when the connection is back."
                )
            } else {
                t!("No UDP reply from mosh-server.")
            };
            let ports = if ports.is_empty() {
                "60000–61000"
            } else {
                ports
            };
            // Through a jump host the UDP can be stopped at either end.
            let check = match route {
                Some(JumpRoute::Direct) => t!(
                    "Through a jump host, check that the target host allows UDP %@.",
                    arg1 = ports
                ),
                Some(JumpRoute::ViaJump) => t!(
                    "Through a jump host, check that the jump host forwards UDP %@ and the target host allows it.",
                    arg1 = ports
                ),
                _ => return said,
            };
            format!("{said} {check}")
        }
        Kind::Roam => {
            let said = t!("Network changed. mosh is reconnecting.");
            match srtt {
                Some(srtt) => format!("{said} · {} ms", srtt.round() as i64),
                None => said,
            }
        }
        Kind::Degrade(Missing::Tmux) => {
            t!(
                "%@ isn't installed here, so this is a plain shell.",
                arg1 = "tmux"
            )
        }
        Kind::Degrade(Missing::Herdr) => {
            t!(
                "%@ isn't installed here, so this is a plain shell.",
                arg1 = "herdr"
            )
        }
        Kind::Degrade(Missing::MoshServer) => {
            t!("mosh-server isn't installed here, so this is SSH.")
        }
        Kind::Installing => t!("Installing. Moshpit reconnects on its own when it's done."),
    }
}

/// The value `read()` last had while it was something: what a piece
/// keeps saying while it fades out (the host's value is already gone).
fn kept<T: Clone + PartialEq + 'static>(read: impl Fn() -> Option<T> + 'static) -> Memo<Option<T>> {
    let last = stored(None::<T>);
    computed(move || match read() {
        Some(value) => {
            last.replace(Some(value.clone()));
            Some(value)
        }
        None => last.with(|v| v.clone()),
    })
}

/// The banner and the notice, laid over the screen under the top bar.
pub(crate) fn over_pane(ctx: Ctx, order: Memo<super::switcher::Order>) -> AnyElement {
    let compact = {
        let ctx = ctx.clone();
        computed(move || ctx.compact())
    };
    let has_return = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.return_target.is_some()))
    };
    view()
        .absolute()
        .inset_0()
        .pointer_events(PointerEvents::BoxNone)
        .child(return_shelf(ctx.clone(), compact))
        .child(
            // Phase C frosted edge feather: gently dissolves scrolling terminal
            // text under the glass top bar (and below any active return shelf)
            // without shifting bar metrics.
            view()
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .top(move || {
                    px(safe_area().top.0
                        + super::bar::height(compact.get())
                        + if has_return.get() {
                            RETURN_SHELF_H
                        } else {
                            0.0
                        })
                })
                .h(px(16.0))
                .gradient_from(move || token("chrome").map(|c| Hsla { a: 0.72, ..c }))
                .gradient_via(move || token("chrome").map(|c| Hsla { a: 0.22, ..c }))
                .gradient_to(move || token("chrome").map(|c| Hsla { a: 0.0, ..c }))
                .bg_linear_to_b()
                .pointer_events(PointerEvents::None)
                .accessibility_elements_hidden(true)
                .test_id("terminal-edge-feather"),
        )
        .child(
            view()
                .absolute()
                .left(px(number("space-page")))
                .right(px(number("space-page")))
                .top(move || {
                    px(safe_area().top.0
                        + super::bar::height(compact.get())
                        + UNDER_BAR
                        + if has_return.get() {
                            RETURN_SHELF_H
                        } else {
                            0.0
                        })
                })
                .gap(px(8.0))
                .pointer_events(PointerEvents::BoxNone)
                .test_id("terminal-banners")
                .child(banner_slot(ctx.clone()))
                .child(notice_slot(ctx.clone()))
                .child(jump_notice(ctx.clone()))
                // The swipe's dots, under whatever banner is up.
                .child(super::switcher::dots(ctx, order)),
        )
        .into_element()
}

/// Full-width frosted shelf holding the Ping-Pong return strip directly below
/// the top bar so underlying terminal pixels never peek around its 16 pt ends.
fn return_shelf(ctx: Ctx, compact: Memo<bool>) -> AnyElement {
    let target = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.return_target.clone()))
    };
    dynamic(move || {
        let Some(target) = target.get() else {
            return view().pointer_events(PointerEvents::None).into_element();
        };
        let ctx = ctx.clone();
        untracked(move || {
            let text_label = t!(
                "Return: %@",
                arg1 = format!("{} · @{}", target.label, target.host)
            );
            let pill = view()
                .w_full()
                .min_h(px(44.0))
                .flex_row()
                .items_center()
                .rounded_full()
                .border_curve(BorderCurve::Continuous)
                .bg(move || token("surface-elevated"))
                .border(px(0.5))
                .border_color(move || token("primary-border"))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(44.0))
                        .ps(px(14.0))
                        .pe(px(6.0))
                        .py(px(8.0))
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .role(AccessibilityRole::Button)
                        .label(text_label.clone())
                        .test_id("terminal-return-bar")
                        .active(|s| s.opacity(0.65))
                        .on_press(ctx.asking(Intent::ReturnPrevious))
                        .child(
                            icon("arrow.uturn.backward")
                                .size(IconSize::Sm)
                                .tone(Tone::Primary),
                        )
                        .child(
                            chrome_text(TextToken::Subhead, text_label)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(move || token("foreground"))
                                .flex_1()
                                .min_w(px(0.0)),
                        ),
                )
                .child(
                    icon_button("xmark", t!("Dismiss"))
                        .variant(IconVariant::Ghost)
                        .size(IconButtonSize::Sm)
                        .test_id("terminal-return-dismiss")
                        .on_press(ctx.asking(Intent::ReturnDismiss)),
                );
            view()
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .top(move || px(safe_area().top.0 + super::bar::height(compact.get())))
                .h(px(RETURN_SHELF_H))
                .px(px(number("space-page")))
                .justify_center()
                .backdrop_blur(px(24.0))
                .bg(move || token("chrome"))
                .pointer_events(PointerEvents::BoxNone)
                .test_id("terminal-return-shelf")
                .child(apply_shadow_lg(pill))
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
        })
    })
    .into_element()
}

/// The one banner (§6.3): the kind the host posts, made again only when
/// the kind changes, so a roam's round trip updates its words in place.
fn banner_slot(ctx: Ctx) -> AnyElement {
    let posted = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.banner.as_ref().map(Kind::of)))
    };
    // A roam shows only once it has lasted ROAM_GRACE: coming back from
    // the background, iOS reports a new path and mosh's next reply ends the
    // roam a moment later — the banner flashed by on every return.
    let roam_due = signal(false);
    let timer = stored(None::<Spawned<()>>);
    effect(move || {
        let roaming = posted.get() == Some(Kind::Roam);
        timer.replace(None);
        roam_due.set(false);
        if roaming {
            timer.replace(Some(set_timeout(ROAM_GRACE, move || roam_due.set(true))));
        }
    });
    let current = computed(move || match posted.get() {
        Some(Kind::Roam) if !roam_due.get() => None,
        kind => kind,
    });
    let last = kept(move || current.get());
    dynamic(move || {
        let kind = last.get();
        let ctx = ctx.clone();
        untracked(move || match kind {
            Some(kind) => banner_view(kind, current, ctx),
            None => view().into_element(),
        })
    })
    .into_element()
}

fn banner_view(kind: Kind, current: Memo<Option<Kind>>, ctx: Ctx) -> AnyElement {
    let chrome = ctx.chrome;
    let words = move || -> SharedString {
        chrome
            .with(|c| match &c.banner {
                Some(BannerModel::Roam { srtt, .. }) => banner_words(kind, *srtt, false, None, ""),
                Some(BannerModel::ReturnPath {
                    typed,
                    route,
                    ports,
                }) => banner_words(kind, None, *typed, *route, ports),
                _ => banner_words(kind, None, false, None, ""),
            })
            .into()
    };
    let shown = move || current.get() == Some(kind);
    match kind {
        Kind::ReturnPath => banner(BannerTone::Warning, words)
            .icon("wifi.exclamationmark")
            .action(t!("Use SSH"), {
                // Through a jump host on a UDP route of its own, "Use SSH"
                // asks whether that is for now or for good.
                let ctx = ctx.clone();
                move || {
                    if ctx.chrome.with_untracked(|c| c.jump_mosh) {
                        super::bar::confirm_ssh_for_now_or_good(&ctx);
                    } else {
                        ctx.ask(Intent::BannerAction);
                    }
                }
            })
            .action_test_id("mosh-returnpath-switch-ssh")
            .on_close(ctx.asking(Intent::BannerDismiss))
            .close_test_id("mosh-returnpath-dismiss")
            .test_id("mosh-returnpath-banner"),
        Kind::Degrade(_) => banner(BannerTone::Warning, words)
            .action(t!("Install…"), ctx.asking(Intent::BannerAction))
            .action_test_id("host-banner-install")
            .on_close(ctx.asking(Intent::BannerDismiss))
            .close_test_id("host-banner-dismiss")
            .test_id("host-banner"),
        Kind::Installing => banner(BannerTone::Info, words)
            .icon("arrow.down.circle")
            .on_close(ctx.asking(Intent::BannerDismiss))
            .close_test_id("host-banner-dismiss")
            .test_id("host-banner-installing"),
        Kind::Roam => banner(BannerTone::Info, words)
            .icon("antenna.radiowaves.left.and.right")
            .test_id("roam-banner"),
    }
    .floating()
    .shown(shown)
    .still(move || chrome.with_untracked(|c| c.still))
    .into_element()
}

/// The multiplexer's notice (§6.3): its words, and its remedy, if it has
/// one.
fn notice_slot(ctx: Ctx) -> AnyElement {
    let current = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.notice.clone()))
    };
    let last = kept(move || current.get());
    dynamic(move || {
        let notice = last.get();
        let ctx = ctx.clone();
        untracked(move || match notice {
            Some(Notice { text, action }) => {
                let said = text.clone();
                let mut notice = banner(BannerTone::Info, move || said.clone().into())
                    .floating()
                    .shown(move || current.with(|n| n.as_ref().is_some_and(|n| n.text == text)))
                    .test_id("terminal-notice");
                if let Some(action) = action {
                    notice = notice
                        .action(action, ctx.asking(Intent::NoticeAction))
                        .action_test_id("terminal-notice-action");
                }
                notice.into_element()
            }
            None => view().into_element(),
        })
    })
    .into_element()
}

/// How long the jump-host notice stays before it goes by itself.
const JUMP_NOTICE_HOLD: Timer = Timer::from_secs(6);

/// How long a roam lasts before its banner shows: a return from the
/// background roams for a moment, and says nothing.
const ROAM_GRACE: Timer = Timer::from_millis(1500);

/// A connection saved as mosh but dialled over SSH because it goes through
/// a jump host says so once per session, when it is live: an info banner
/// that goes by itself after a few seconds or when closed. Never a modal.
fn jump_notice(ctx: Ctx) -> AnyElement {
    let chrome = ctx.chrome;
    // Up from the first live frame; once it has gone it stays gone.
    let gone = signal(false);
    let armed = signal(false);
    let asking = signal(false);
    let shown = computed(move || {
        !gone.get() && chrome.with(|c| c.jump_ssh && c.state == super::model::LinkState::Live)
    });
    let timer = stored(None::<Spawned<()>>);
    effect(move || {
        if shown.get() && !armed.get_untracked() {
            armed.set(true);
            // Not while its sheet asks: going would drop the answer.
            timer.replace(Some(set_timeout(JUMP_NOTICE_HOLD, move || {
                if !asking.get_untracked() {
                    gone.set(true);
                }
            })));
        }
    });
    banner(BannerTone::Info, || {
        t!("This connection goes through a jump host over SSH. mosh can use UDP instead.").into()
    })
    .action(t!("Use UDP…"), {
        let ctx = ctx.clone();
        move || {
            asking.set(true);
            super::bar::pick_udp_route(&ctx, move || {
                asking.set(false);
                gone.set(true);
            });
        }
    })
    .action_test_id("terminal-jump-notice-udp")
    .floating()
    .shown(move || shown.get())
    .on_close(move || gone.set(true))
    .close_test_id("terminal-jump-notice-dismiss")
    .test_id("terminal-jump-notice")
    .into_element()
}

/// A link chip coming in: up from below as it fades in (a toast's).
fn chip_enter() -> MotionSpec {
    MotionSpec::new(KeyframeTiming::new(Duration::Slow.nominal_ms()).easing(ENTER))
        .values(MotionChannel::Opacity, [0.0, 1.0])
        .values(MotionChannel::TranslateY, [distance::ENTER, 0.0])
}

/// A link chip going: it fades out where it is.
fn chip_leave() -> MotionSpec {
    MotionSpec::new(KeyframeTiming::new(Duration::Base.nominal_ms()).easing(LEAVE))
        .values(MotionChannel::Opacity, [1.0, 0.0])
}

/// The chip that opens a link just copied (§6.3, 复制链接芯片): a toast's
/// surface — `popover`, `radius-lg`, a `border-strong` hairline, the large
/// shadow — with the link symbol and "Open <host>", 8 pt above the
/// shortcut bar. It shows while the host posts the link, and fades out
/// where it is when the host takes it away.
pub(crate) fn link_chip(ctx: Ctx) -> AnyElement {
    let current = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.link.clone()))
    };
    let last = kept(move || current.get());
    let reduced = reduce_motion();
    view()
        .absolute()
        .left(px(number("space-page")))
        .right(px(number("space-page")))
        .bottom(px(ABOVE_BAR))
        .items_center()
        .pointer_events(PointerEvents::BoxNone)
        .child(dynamic(move || {
            let host = last.get();
            let ctx = ctx.clone();
            untracked(move || {
                let Some(host) = host else {
                    return view().into_element();
                };
                let mounted = signal(true);
                let moving = stored(None::<Motion>);
                let pending = stored(None::<Spawned<()>>);
                let this = host.clone();
                let showing =
                    computed(move || current.with(|l| l.as_deref() == Some(this.as_str())));
                effect(move || {
                    let show = showing.get();
                    if let Some(timer) = pending.replace(None) {
                        timer.cancel();
                    }
                    let m = moving.get().filter(|_| !reduced);
                    match (show, m) {
                        (true, Some(m)) => {
                            mounted.set(true);
                            drop(m.play(chip_enter()));
                        }
                        (true, None) => mounted.set(true),
                        (false, Some(m)) => {
                            drop(m.play(chip_leave()));
                            pending.replace(Some(set_timeout(
                                Timer::from_millis(Duration::Base.nominal_ms() as u64),
                                move || mounted.set(false),
                            )));
                        }
                        (false, None) => mounted.set(false),
                    }
                });
                let label = t!("Open %@", arg1 = host);
                when(
                    move || mounted.get(),
                    move || {
                        let mut chip = apply_shadow_lg(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .min_h(px(44.0))
                                .px(px(16.0))
                                .py(px(10.0))
                                .rounded(px(number("radius-lg")))
                                .border_curve(BorderCurve::Continuous)
                                .bg(move || token("popover"))
                                .border(px(0.5))
                                .border_color(move || token("border-strong")),
                        )
                        .role(AccessibilityRole::Link)
                        .label(label.clone())
                        .test_id("terminal-open-link")
                        .active(|s| s.bg(move || token("accent")))
                        .on_press(ctx.asking(Intent::OpenLink))
                        .child(icon("link").size(IconSize::Sm).tone(Tone::Primary))
                        .child(
                            chrome_text(TextToken::Subhead, label.clone())
                                .number_of_lines(1u32)
                                .flex_shrink(1.0)
                                .text_color(move || token("popover-foreground")),
                        );
                        if !reduced {
                            let m = motion().entering(chip_enter());
                            moving.replace(Some(m));
                            chip = chip.bind_motion(&m);
                        }
                        chip
                    },
                )
                .into_element()
            })
        }))
        .into_element()
}

/// Floating bottom-right pill while reading scrollback (`↓` jump to bottom +
/// `🔍` find), both full 44×44 pt touch targets (P1-1). Hidden while a
/// bottom panel is up so it never overlaps voice/image panels.
pub(crate) fn scrollback_pill(ctx: Ctx) -> AnyElement {
    let shown = {
        let ctx = ctx.clone();
        computed(move || {
            ctx.chrome.with(|c| c.scrolled_up)
                && ctx.dictation.with(Option::is_none)
                && ctx.attachment.with(Option::is_none)
                && ctx.preview.with(Option::is_none)
        })
    };
    when(
        move || shown.get(),
        move || {
            apply_shadow_lg(
                view()
                    .absolute()
                    .right(px(12.0))
                    .bottom(px(10.0))
                    .flex_row()
                    .items_center()
                    .rounded_full()
                    .border_curve(BorderCurve::Continuous)
                    .backdrop_blur(px(24.0))
                    .bg(move || token("chrome-pill"))
                    .border(px(0.5))
                    .border_color(move || token("chrome-pill-border")),
            )
            .test_id("terminal-scrollback-pill")
            .child(
                icon_button("magnifyingglass", t!("Find"))
                    .variant(IconVariant::Ghost)
                    .size(IconButtonSize::Md)
                    .test_id("terminal-scrollback-find")
                    .on_press(ctx.asking(Intent::Find)),
            )
            .child(
                view()
                    .w(px(0.5))
                    .h(px(20.0))
                    .bg(move || token("border"))
                    .accessibility_elements_hidden(true),
            )
            .child(
                icon_button("arrow.down.to.line", t!("Jump to bottom"))
                    .variant(IconVariant::Ghost)
                    .size(IconButtonSize::Md)
                    .tone(Tone::Primary)
                    .test_id("terminal-scrollback-bottom")
                    .on_press(ctx.asking(Intent::ScrollToBottom)),
            )
            .into_element()
        },
    )
    .into_element()
}

/// Explicit 2.5 s notice shown when B676 safety guard downgrades voice Send
/// to Insert (P1-2), offering a one-tap `Send ⏎` button.
pub(crate) fn voice_notice(ctx: Ctx) -> AnyElement {
    let notice = {
        let ctx = ctx.clone();
        computed(move || ctx.chrome.with(|c| c.voice_notice.clone()))
    };
    view()
        .absolute()
        .left(px(number("space-page")))
        .right(px(number("space-page")))
        .bottom(px(ABOVE_BAR))
        .pointer_events(PointerEvents::BoxNone)
        .child(dynamic(move || {
            let text_msg = notice.get();
            let ctx = ctx.clone();
            untracked(move || {
                let Some(text_msg) = text_msg else {
                    return view().into_element();
                };
                apply_shadow_lg(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .pl(px(12.0))
                        .pr(px(8.0))
                        .py(px(8.0))
                        .rounded(px(number("radius-lg")))
                        .border_curve(BorderCurve::Continuous)
                        .bg(move || token("popover"))
                        .border(px(0.5))
                        .border_color(move || token("chrome-pill-border")),
                )
                .test_id("terminal-voice-notice")
                .child(
                    icon("info.circle.fill")
                        .size(IconSize::Sm)
                        .tone(Tone::Warning),
                )
                .child(
                    chrome_text(TextToken::Caption, text_msg)
                        .flex_1()
                        .text_color(move || token("popover-foreground")),
                )
                .child(
                    button(t!("Send"))
                        .variant(Variant::Primary)
                        .size(Size::Sm)
                        .icon("return")
                        .test_id("voice-notice-send")
                        .on_press(ctx.asking(Intent::VoiceSendReturn)),
                )
                .child(
                    icon_button("xmark", t!("Dismiss"))
                        .variant(IconVariant::Ghost)
                        .size(IconButtonSize::Sm)
                        .test_id("voice-notice-dismiss")
                        .on_press(ctx.asking(Intent::VoiceNoticeDismiss)),
                )
                .into_element()
            })
        }))
        .into_element()
}

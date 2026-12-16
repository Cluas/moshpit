//! Signal Room floating bottom confirmation and action sheet.
//!
//! Replaces OS `.actionSheet()` popovers and `.alert()` delete prompts with a
//! unified floating bottom card on the `ui` layer's semantic tokens. Renders
//! nothing when closed so closed pages keep clean accessibility trees.

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::ui::{
    icon::{IconSize, Tone, icon},
    motion::{Duration, ENTER},
    tokens::{apply_shadow_lg, token},
    typography::TextToken,
};

/// One action offered by [`ConfirmSheet`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmAction {
    pub id: String,
    pub label: String,
    pub subtitle: Option<String>,
    pub symbol: Option<&'static str>,
    pub destructive: bool,
}

impl ConfirmAction {
    /// An ordinary action with `id` and visible `label`.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            subtitle: None,
            symbol: None,
            destructive: false,
        }
    }

    /// A destructive action with `id` and visible `label`.
    pub fn destructive(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            subtitle: None,
            symbol: None,
            destructive: true,
        }
    }

    /// Attaches an SF Symbol shown on multi-action sheet rows.
    pub fn symbol(mut self, symbol: &'static str) -> Self {
        self.symbol = Some(symbol);
        self
    }

    /// Attaches a monospaced/secondary subtitle under `label`.
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        let value = subtitle.into();
        self.subtitle = (!value.is_empty()).then_some(value);
        self
    }
}

/// Content and actions of a floating confirmation / action sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmSheet {
    pub title: String,
    pub context: Option<String>,
    pub message: Option<String>,
    pub symbol: Option<&'static str>,
    pub destructive_header: bool,
    pub actions: Vec<ConfirmAction>,
    pub cancel: String,
}

impl ConfirmSheet {
    /// Starts a sheet with `title` and `cancel` label.
    pub fn new(title: impl Into<String>, cancel: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            context: None,
            message: None,
            symbol: None,
            destructive_header: false,
            actions: Vec::new(),
            cancel: cancel.into(),
        }
    }

    /// Sets the monospaced context pill under the title (e.g. host or command).
    pub fn context(mut self, context: impl Into<String>) -> Self {
        let value = context.into();
        self.context = (!value.is_empty()).then_some(value);
        self
    }

    /// Sets the explanatory description under the title / context.
    pub fn message(mut self, message: impl Into<String>) -> Self {
        let value = message.into();
        self.message = (!value.is_empty()).then_some(value);
        self
    }

    /// Sets the leading header SF Symbol badge.
    pub fn symbol(mut self, symbol: &'static str) -> Self {
        self.symbol = Some(symbol);
        self
    }

    /// Uses destructive styling for the header badge.
    pub fn destructive_header(mut self, destructive: bool) -> Self {
        self.destructive_header = destructive;
        self
    }

    /// Appends an action button.
    pub fn action(mut self, action: ConfirmAction) -> Self {
        self.actions.push(action);
        self
    }

    /// Appends several action buttons.
    pub fn actions(mut self, actions: impl IntoIterator<Item = ConfirmAction>) -> Self {
        self.actions.extend(actions);
        self
    }
}

#[derive(Clone)]
struct PendingConfirm {
    id: u64,
    sheet: ConfirmSheet,
    on_answer: Rc<dyn Fn(Option<String>)>,
}

impl PartialEq for PendingConfirm {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// Per-screen controller holding an optional active floating confirmation sheet.
#[derive(Clone, Copy)]
pub struct ConfirmController {
    pending: Signal<Option<PendingConfirm>>,
    next_id: Signal<u64>,
}

impl Default for ConfirmController {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfirmController {
    /// Creates an idle controller with no sheet shown.
    pub fn new() -> Self {
        Self {
            pending: signal(None),
            next_id: signal(0),
        }
    }

    /// Whether a sheet is currently open.
    pub fn is_open(self) -> bool {
        self.pending.with_untracked(|p| p.is_some())
    }

    /// Presents `sheet` and delivers `Some(action_id)` or `None` (cancelled) once.
    pub fn ask(self, mut sheet: ConfirmSheet, on_answer: impl Fn(Option<String>) + 'static) {
        let all_destructive =
            !sheet.actions.is_empty() && sheet.actions.iter().all(|a| a.destructive);
        if all_destructive && !sheet.destructive_header {
            sheet.destructive_header = true;
        }
        if sheet.symbol.is_none() && sheet.destructive_header {
            sheet.symbol = Some("exclamationmark.triangle.fill");
        }
        if let Some(previous) = self.pending.with_untracked(|p| p.clone()) {
            self.pending.set(None);
            (previous.on_answer)(None);
        }
        let id = self.next_id.with_untracked(|n| *n).wrapping_add(1);
        self.next_id.set(id);
        self.pending.set(Some(PendingConfirm {
            id,
            sheet,
            on_answer: Rc::new(on_answer),
        }));
    }

    /// Cancels any active sheet.
    pub fn dismiss(self) {
        self.pick(None);
    }

    fn pick(self, choice: Option<String>) {
        let Some(current) = self.pending.with_untracked(|p| p.clone()) else {
            return;
        };
        self.pending.set(None);
        (current.on_answer)(choice);
    }

    /// Renders the overlay over its host screen while open.
    pub fn overlay(self) -> AnyElement {
        dynamic(move || {
            let Some(current) = self.pending.get() else {
                return view().into_element();
            };
            untracked(move || render_sheet(self, &current.sheet))
        })
        .into_element()
    }
}

fn render_sheet(ctrl: ConfirmController, sheet: &ConfirmSheet) -> AnyElement {
    let reduced = reduce_motion();

    let scrim = view()
        .absolute()
        .inset_0()
        .bg(move || token("scrim"))
        .accessibility_elements_hidden(true)
        .test_id("confirm-sheet-backdrop")
        .on_press(move || ctrl.dismiss());

    let grabber = view().w_full().items_center().child(
        view()
            .w(px(36.0))
            .h(px(4.0))
            .rounded_full()
            .bg(move || token("border-strong"))
            .accessibility_elements_hidden(true),
    );

    let mut header_text = view().flex_1().min_w(px(0.0)).gap(px(6.0)).child(
        TextToken::Headline
            .apply(text(sheet.title.clone()))
            .number_of_lines(2u32)
            .text_color(move || token("foreground"))
            .test_id("confirm-sheet-title"),
    );

    if let Some(context) = &sheet.context {
        header_text = header_text.child(
            view()
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(7.0))
                .border_curve(BorderCurve::Continuous)
                .bg(move || token("muted"))
                .border(px(0.5))
                .border_color(move || token("border"))
                .child(
                    TextToken::MonoCaption
                        .apply(text(context.clone()))
                        .number_of_lines(2u32)
                        .text_color(move || token("muted-foreground"))
                        .test_id("confirm-sheet-context"),
                ),
        );
    }

    if let Some(message) = &sheet.message {
        header_text = header_text.child(
            TextToken::Subhead
                .apply(text(message.clone()))
                .text_color(move || token("muted-foreground"))
                .test_id("confirm-sheet-message"),
        );
    }

    let mut header_row = view()
        .w_full()
        .flex_row()
        .items_start()
        .gap(px(12.0))
        .px(px(4.0));
    if let Some(symbol) = sheet.symbol {
        let destructive = sheet.destructive_header;
        let badge = view()
            .w(px(36.0))
            .h(px(36.0))
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded(px(10.0))
            .border_curve(BorderCurve::Continuous)
            .border(px(0.5))
            .bg(move || {
                token(if destructive {
                    "destructive-soft"
                } else {
                    "primary-soft"
                })
            })
            .border_color(move || {
                token(if destructive {
                    "destructive-soft"
                } else {
                    "primary-border"
                })
            })
            .child(icon(symbol).size(IconSize::Md).tone(if destructive {
                Tone::Destructive
            } else {
                Tone::Primary
            }));
        header_row = header_row.child(badge);
    }
    header_row = header_row.child(header_text);

    let single_destructive = sheet.actions.len() == 1
        && sheet.actions[0].destructive
        && sheet.actions[0].subtitle.is_none();

    let mut action_rows = view().w_full().gap(px(8.0));
    for action in &sheet.actions {
        action_rows = action_rows.child(action_button(ctrl, action, single_destructive));
    }

    let actions_block: AnyElement = if sheet.actions.len() > 5 {
        scroll()
            .w_full()
            .max_h(px(320.0))
            .child(action_rows)
            .into_element()
    } else {
        action_rows.into_element()
    };

    let cancel_button = cancel_row(ctrl, sheet.cancel.clone());

    let mut card = view()
        .w_full()
        .max_w(px(440.0))
        .p(px(16.0))
        .gap(px(16.0))
        .rounded(px(22.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || token("popover"))
        .border(px(0.5))
        .border_color(move || token("border-strong"))
        .pointer_events(PointerEvents::Auto)
        .test_id("confirm-sheet")
        .child(grabber)
        .child(header_row)
        .child(
            view()
                .w_full()
                .gap(px(8.0))
                .child(actions_block)
                .child(cancel_button),
        );

    if !reduced {
        let enter = MotionSpec::new(KeyframeTiming::new(Duration::Base.nominal_ms()).easing(ENTER))
            .values(MotionChannel::Opacity, [0.0, 1.0])
            .values(MotionChannel::TranslateY, [18.0, 0.0]);
        card = card.bind_motion(&motion().entering(enter));
    }

    view()
        .absolute()
        .inset_0()
        .z_index(90)
        .child(scrim)
        .child(
            view()
                .absolute()
                .inset_0()
                .px(px(12.0))
                .pb(move || px(safe_area().bottom.0.max(8.0)))
                .flex_col()
                .justify_end()
                .items_center()
                .pointer_events(PointerEvents::BoxNone)
                .child(apply_shadow_lg(card)),
        )
        .into_element()
}

fn action_button(
    ctrl: ConfirmController,
    action: &ConfirmAction,
    single_destructive: bool,
) -> AnyElement {
    let id = action.id.clone();
    let label = action.label.clone();
    let subtitle = action.subtitle.clone();
    let centered = subtitle.is_none();

    let (bg_token, border_token, fg_kind) = if single_destructive {
        ("destructive", None, ActionInk::White)
    } else if action.destructive {
        (
            "destructive-soft",
            Some("destructive-soft"),
            ActionInk::Destructive,
        )
    } else {
        ("muted", Some("border"), ActionInk::Foreground)
    };

    let mut content = view()
        .w_full()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(10.0));

    if centered {
        let mut inner = view().flex_row().items_center().gap(px(8.0));
        if !single_destructive && let Some(symbol) = action.symbol {
            inner = inner.child(icon(symbol).size(IconSize::Md).tone(match fg_kind {
                ActionInk::Destructive => Tone::Destructive,
                _ => Tone::Foreground,
            }));
        }
        let text_el = apply_ink(
            TextToken::Body
                .apply(text(label.clone()))
                .font_weight(FontWeight::SEMIBOLD),
            fg_kind,
        );
        inner = inner.child(text_el);
        content = content.justify_center().child(inner);
    } else {
        if let Some(symbol) = action.symbol {
            content = content.child(icon(symbol).size(IconSize::Md).tone(match fg_kind {
                ActionInk::Destructive => Tone::Destructive,
                _ => Tone::Foreground,
            }));
        }
        let mut text_col = view().flex_1().min_w(px(0.0)).gap(px(2.0));
        let title_el = apply_ink(
            TextToken::Body
                .apply(text(label.clone()))
                .font_weight(FontWeight::SEMIBOLD),
            fg_kind,
        );
        text_col = text_col.child(title_el);
        if let Some(sub) = subtitle {
            text_col = text_col.child(
                TextToken::MonoCaption
                    .apply(text(sub))
                    .text_color(move || token("muted-foreground")),
            );
        }
        content = content.child(text_col);
    }

    let mut btn = view()
        .w_full()
        .min_h(px(48.0))
        .justify_center()
        .rounded(px(14.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || token(bg_token))
        .role(AccessibilityRole::Button)
        .label(label)
        .active(|s| s.opacity(0.78))
        .test_id(&format!("confirm-sheet-action-{id}"))
        .on_press(move || ctrl.pick(Some(id.clone())))
        .child(content);

    if let Some(border) = border_token {
        btn = btn.border(px(0.5)).border_color(move || token(border));
    }

    btn.into_element()
}

fn cancel_row(ctrl: ConfirmController, label: String) -> AnyElement {
    view()
        .w_full()
        .min_h(px(48.0))
        .px(px(14.0))
        .py(px(10.0))
        .items_center()
        .justify_center()
        .rounded(px(14.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || token("secondary"))
        .border(px(0.5))
        .border_color(move || token("border"))
        .role(AccessibilityRole::Button)
        .label(label.clone())
        .active(|s| s.opacity(0.78))
        .test_id("confirm-sheet-cancel")
        .on_press(move || ctrl.dismiss())
        .child(
            TextToken::Body
                .apply(text(label))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || token("foreground")),
        )
        .into_element()
}

#[derive(Clone, Copy)]
enum ActionInk {
    White,
    Destructive,
    Foreground,
}

fn apply_ink(el: nsh_core::element::Text, ink: ActionInk) -> nsh_core::element::Text {
    match ink {
        ActionInk::White => el.text_color(move || token("destructive-foreground")),
        ActionInk::Destructive => el.text_color(move || token("destructive-text")),
        ActionInk::Foreground => el.text_color(move || token("foreground")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirm_sheet_builder_sets_fields_and_actions() {
        let sheet = ConfirmSheet::new("Delete foo?", "Cancel")
            .symbol("trash.fill")
            .context("dev@example.com")
            .message("It cannot be undone.")
            .destructive_header(true)
            .action(
                ConfirmAction::destructive("delete", "Delete")
                    .subtitle("Removes stored entry")
                    .symbol("trash"),
            )
            .action(ConfirmAction::new("keep", "Keep"));

        assert_eq!(sheet.title, "Delete foo?");
        assert_eq!(sheet.cancel, "Cancel");
        assert_eq!(sheet.symbol, Some("trash.fill"));
        assert_eq!(sheet.context.as_deref(), Some("dev@example.com"));
        assert_eq!(sheet.message.as_deref(), Some("It cannot be undone."));
        assert!(sheet.destructive_header);
        assert_eq!(sheet.actions.len(), 2);
        assert!(sheet.actions[0].destructive);
        assert_eq!(
            sheet.actions[0].subtitle.as_deref(),
            Some("Removes stored entry")
        );
        assert_eq!(sheet.actions[0].symbol, Some("trash"));
        assert!(!sheet.actions[1].destructive);
    }
}

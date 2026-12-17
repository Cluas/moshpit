//! Signal Room floating bottom confirmation sheet (`ui/src/ui/confirm.rs`)
//! on a headless engine: delivers an action choice once, cancels cleanly via
//! button or backdrop, cancels the prior callback when replaced while open, and
//! keeps every interactive control >= 44 pt.

mod common;

use common::{App, steady};
use moshpit_ui::{
    screen::Params,
    ui::confirm::{ConfirmAction, ConfirmController, ConfirmSheet},
};
use nsh_core::{
    Points, Size,
    element::Root,
    platform::{HostEnvironment, Idiom, Os},
    prelude::*,
};
use nsh_engine::EngineConfig;

#[derive(Clone, PartialEq, Props)]
struct ConfirmHostProps {
    pub surface: Prop<u64>,
}

#[component]
fn ConfirmHost(_props: ConfirmHostProps) -> impl IntoElement {
    let ctrl = ConfirmController::new();
    let answers = signal(Vec::<String>::new());

    let push_answer = move |choice: Option<String>| {
        answers.update(|list| list.push(choice.unwrap_or_else(|| "cancel".to_owned())));
    };

    let ask_destructive = move || {
        ctrl.ask(
            ConfirmSheet::new("Delete item?", "Cancel")
                .symbol("trash.fill")
                .context("dev@example.com")
                .message("It cannot be undone.")
                .action(ConfirmAction::destructive("delete", "Delete")),
            push_answer,
        );
    };
    let ask_multi = move || {
        ctrl.ask(
            ConfirmSheet::new("Key actions", "Cancel")
                .symbol("key.fill")
                .action(ConfirmAction::new("copy", "Copy Public Key").symbol("doc.on.doc"))
                .action(ConfirmAction::destructive("delete", "Delete Key").symbol("trash")),
            push_answer,
        );
    };

    view()
        .size_full()
        .test_id("confirm-host")
        .child(
            view()
                .min_h(px(44.0))
                .role(AccessibilityRole::Button)
                .label("Ask destructive")
                .test_id("ask-destructive")
                .on_press(ask_destructive),
        )
        .child(
            view()
                .min_h(px(44.0))
                .role(AccessibilityRole::Button)
                .label("Ask multi")
                .test_id("ask-multi")
                .on_press(ask_multi),
        )
        .child(dynamic(move || {
            let summary = answers.get().join(",");
            text(summary).test_id("confirm-answers").into_element()
        }))
        .child(ctrl.overlay())
}

fn start_host() -> App {
    let root = Root::new::<ConfirmHost>(|| ConfirmHostProps {
        surface: 0u64.into(),
    })
    .translations(moshpit_ui::strings::translations());
    let mut config = EngineConfig::new(root);
    config.viewport = Size::new(Points(402.0), Points(874.0));
    config.environment.os = Os::Ios;
    config.environment.idiom = Idiom::Phone;
    config.environment.pixel_ratio = 3.0;
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    HostEnvironment {
        locale: Params::default().nsh_locale(),
        font_scale: None,
    }
    .apply(&mut config.environment);
    let mut app = common::headless(config);
    app.wait_for("id:confirm-host").unwrap();
    steady(&mut app);
    App(app)
}

#[test]
fn delivers_action_once_cancels_cleanly_and_meets_min_hit_target() {
    let mut app = start_host();
    assert!(!app.screen().matches("id:confirm-sheet").unwrap_or(false));

    app.press("id:ask-destructive").unwrap();
    app.wait_for("id:confirm-sheet").unwrap();
    assert!(app.screen().shows("Delete item?"));
    assert!(app.screen().shows("dev@example.com"));
    assert!(app.screen().shows("It cannot be undone."));

    for selector in ["id:confirm-sheet-action-delete", "id:confirm-sheet-cancel"] {
        let id = app.screen().id(selector).expect(selector);
        let node = app
            .screen()
            .layout_nodes()
            .into_iter()
            .find(|n| n.id == id)
            .expect(selector);
        assert!(
            node.bounds.size.height.0 >= 44.0,
            "{selector} height {}",
            node.bounds.size.height.0
        );
    }

    app.press("id:confirm-sheet-action-delete").unwrap();
    assert!(!app.screen().matches("id:confirm-sheet").unwrap_or(false));
    app.wait_for("text:delete").unwrap();

    // Opening a second sheet while the first is open cancels the first with None.
    app.press("id:ask-destructive").unwrap();
    app.wait_for("id:confirm-sheet").unwrap();
    app.press("id:ask-multi").unwrap();
    app.wait_for("id:confirm-sheet-action-copy").unwrap();
    app.press("id:confirm-sheet-cancel").unwrap();
    assert!(!app.screen().matches("id:confirm-sheet").unwrap_or(false));
    app.wait_for("text:delete,cancel,cancel").unwrap();

    // Backdrop press cancels too.
    app.press("id:ask-multi").unwrap();
    app.wait_for("id:confirm-sheet-backdrop").unwrap();
    app.press("id:confirm-sheet-backdrop").unwrap();
    assert!(!app.screen().matches("id:confirm-sheet").unwrap_or(false));
    app.wait_for("text:delete,cancel,cancel,cancel").unwrap();
}

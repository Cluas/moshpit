//! Settings › Appearance › Companion: the pixel companion's entry row on
//! Appearance and its dedicated card page (toggles, talking sprite, nickname,
//! growth progress, traits and history).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use moshpit_pet::{
    PetInfo, PetView, Pose, Style,
    talk::{Chatter, Cue},
    view::ChangeView,
};
use nsh_core::prelude::*;

use crate::{
    boundary::Tell,
    home::{
        pet::{label_of, play_in, say_into, species_kind, species_name},
        talk::{Fill, line},
    },
    settings::{Part, Setting},
    ui::{
        bubble::speech,
        companion::{Figure, companion},
        control::switch,
        field::{field, text_input},
        row::{Row, row},
        section::{Inset, section},
        tokens::{number, token},
        typography::TextToken,
    },
};

/// The host's companion state signal.
pub(crate) type PetSignal = Signal<Option<PetView>>;

/// Whether the pixel companion is enabled.
fn is_shown(pet: PetSignal) -> bool {
    pet.with(|p| {
        p.as_ref()
            .is_none_or(|p| p.shown && p.style == Style::Pixel)
    })
}

/// The companion's figure on its row and card: the egg, or the pet idle.
fn pet_figure(pet: PetSignal) -> impl Fn() -> Figure + 'static {
    move || {
        pet.with(|p| {
            let p = p.as_ref();
            match p.and_then(|p| p.pet.as_ref()).and_then(|i| i.look()) {
                Some(look) => Figure::Pet {
                    look,
                    pose: Pose::Idle,
                },
                None => Figure::Egg {
                    ready: p.and_then(|p| p.egg).is_some_and(|e| e.ready),
                    wobble: false,
                },
            }
        })
    }
}

/// A stage's name.
fn stage_name(stage: u8) -> String {
    match stage {
        0 => t!("Hatchling"),
        1 => t!("Grown"),
        _ => t!("Seasoned"),
    }
}

/// The pet's name: the one it was given, or its species'.
fn pet_name(info: &PetInfo) -> String {
    if info.name.is_empty() {
        species_name(&info.species)
    } else {
        info.name.clone()
    }
}

/// Appearance's single-row Companion entry: opens [`card`] where the
/// companion's switches and growth card live, keeping Appearance focused on
/// app chrome styling.
pub(crate) fn entry_row(pet: PetSignal, tell: &Tell) -> AnyElement {
    let figure = view()
        .w(px(44.0))
        .h(px(32.0))
        .rounded(px(8.0))
        .border_curve(BorderCurve::Continuous)
        .bg(move || token("surface-recessed"))
        .border(px(0.5))
        .border_color(move || token("border"))
        .items_center()
        .justify_center()
        .child(companion(pet_figure(pet), 26.0));
    let value = move || -> SharedString {
        if !is_shown(pet) {
            return t!("Off").into();
        }
        pet.with(|p| match p.as_ref().and_then(|p| p.pet.as_ref()) {
            Some(info) => pet_name(info),
            None => t!("Egg"),
        })
        .into()
    };
    let open = {
        let tell = tell.clone();
        move || tell(Part::Companion.event())
    };
    section()
        .header(t!("COMPANION"))
        .row(
            row(t!("Pixel Companion"))
                .subtitle(t!("On the Dynamic Island, the lock screen and Home"))
                .wrap_subtitle()
                .center_value()
                .leading(figure)
                .value_with(value)
                .chevron()
                .on_press(open)
                .test_id("settings-companion-card"),
        )
        .test_id("settings-companion")
        .into_element()
}

/// Days from `from` to `to`, whole.
fn days_between(from: i64, to: i64) -> i64 {
    ((to - from).max(0)) / 86_400
}

/// A trait's id in words.
fn trait_word(id: &str) -> String {
    match id {
        "natural" => t!("Natural"),
        "peach" => t!("Peach"),
        "mint" => t!("Mint"),
        "sky" => t!("Sky"),
        "lilac" => t!("Lilac"),
        "sand" => t!("Sand"),
        "slate" => t!("Slate"),
        "rose" => t!("Rose"),
        "moss" => t!("Moss"),
        "charcoal" => t!("Charcoal"),
        "aurora" => t!("Aurora"),
        "plain" => t!("Plain"),
        "spots" => t!("Spots"),
        "stripes" => t!("Stripes"),
        "patch" => t!("Belly Patch"),
        "round" => t!("Round"),
        "lidded" => t!("Sleepy"),
        "starry" => t!("Starry"),
        "button" => t!("Button"),
        "short" => t!("Short"),
        "standard" => t!("Standard"),
        "tall" => t!("Tall"),
        "sprout" => t!("a sprout"),
        "moss_tuft" => t!("a tuft of moss"),
        "crystal" => t!("a crystal"),
        "freckles" => t!("freckles"),
        "star_mark" => t!("a star"),
        other => other.to_owned(),
    }
}

/// A stage's change in words.
fn change_words(change: &ChangeView) -> String {
    let what = trait_word(&change.what);
    match change.kind.as_str() {
        "fur" => t!("New fur: %@", arg1 = what),
        "pattern" => t!("New pattern: %@", arg1 = what),
        "grew" => t!("Grew %@", arg1 = what),
        _ => t!("New eyes: %@", arg1 = what),
    }
}

/// An easter egg found, in words.
fn found_words(id: &str) -> Option<String> {
    match id {
        "night" => Some(t!("Hatched at three in the morning")),
        "roam" => Some(t!("Made it through a network change")),
        "gold" => Some(t!("A thousand tasks together")),
        "sudo" => Some(t!("Named sudo")),
        _ => None,
    }
}

/// The card's big sprite, on a row of its own: a tap pets it and, as on
/// Home, it answers with a line in a bubble on its leading side (B607).
fn talking_sprite(pet: PetSignal, hour: Signal<u8>) -> AnyElement {
    let saying = signal(None::<(u64, String)>);
    let said = Rc::new(Cell::new(0_u64));
    let chatter = Rc::new(RefCell::new(Chatter::default()));
    let showing = signal(None::<Figure>);
    let base = Rc::new(pet_figure(pet));
    let hatched = computed(move || pet.with(|p| p.as_ref().is_some_and(|p| p.pet.is_some())));
    let press = move || {
        let Some(view) = pet.get_untracked() else {
            return;
        };
        let Some(look) = view.pet.as_ref().and_then(|p| p.look()) else {
            return;
        };
        haptic(Haptic::Impact(HapticImpact::Light));
        play_in(
            showing,
            Figure::Pet {
                look,
                pose: Pose::Petted,
            },
        );
        let now = nsh_core::time::unix_ms() / 1000.0;
        let said_now = line(
            &mut chatter.borrow_mut(),
            Cue::Tap,
            &view,
            hour.get_untracked(),
            Fill::default(),
            now,
        );
        if let Some((name, words)) = said_now {
            say_into(saying, &said, name, words);
        }
    };
    let sprite = move || {
        let base = base.clone();
        view()
            .w(px(120.0))
            .h(px(120.0))
            .rounded(px(number("radius")))
            .bg(move || token("muted"))
            .items_center()
            .justify_center()
            .test_id("settings-pet-sprite")
            .child(companion(
                move || showing.get().unwrap_or_else(|| base()),
                96.0,
            ))
    };
    let sprite = dynamic(move || {
        if hatched.get() {
            let (sprite, press) = (sprite.clone(), press.clone());
            untracked(move || {
                sprite()
                    .role(AccessibilityRole::Button)
                    .label(move || pet.with(|p| p.as_ref().map(label_of).unwrap_or_default()))
                    .hint(|| t!("Tap to pet"))
                    .on_press(press)
                    .into_element()
            })
        } else {
            let sprite = sprite.clone();
            untracked(move || sprite().into_element())
        }
    });
    view()
        .w_full()
        .flex_row()
        .items_center()
        .child(
            view()
                .flex_1()
                .items_end()
                .justify_center()
                .pr(px(6.0))
                .pointer_events(PointerEvents::None)
                .child(speech(saying)),
        )
        .child(sprite)
        .child(view().flex_1())
        .into_element()
}

/// The companion's toggles (shown + talk).
fn controls(pet: PetSignal, tell: &Tell) -> AnyElement {
    let on = move || is_shown(pet);
    let toggle = {
        let tell = tell.clone();
        move |on: bool| {
            let style = if on { Style::Pixel } else { Style::Minimal };
            tell(Setting::Companion(style, on).event())
        }
    };
    let talks = move || pet.with(|p| p.as_ref().is_none_or(|p| p.talk));
    let talk = {
        let tell = tell.clone();
        move |on: bool| tell(Setting::PetTalk(on).event())
    };
    section()
        .row(
            row(t!("Pixel Companion"))
                .subtitle(t!("On the Dynamic Island, the lock screen and Home"))
                .wrap_subtitle()
                .trailing(
                    switch(on, toggle)
                        .label(t!("Pixel Companion"))
                        .test_id("settings-companion-shown"),
                ),
        )
        .row(
            row(t!("Let It Talk"))
                .subtitle(t!("A short line on Home now and then"))
                .wrap_subtitle()
                .disabled(move || !on())
                .trailing(
                    switch(talks, talk)
                        .disabled(move || !on())
                        .label(t!("Let It Talk"))
                        .test_id("settings-companion-talk"),
                ),
        )
        .footer(t!(
            "Tap it on Home and it reacts. On the Dynamic Island and the lock screen it changes pose but doesn't move. Each server's mark becomes a pixel creature too."
        ))
        .test_id("settings-companion-controls")
        .into_element()
}

/// The companion's page (Appearance › Pixel Companion): its toggles, who it
/// is, how it grows, what it's made of and what changed.
pub(crate) fn card(pet: PetSignal, hour: Signal<u8>, tell: &Tell) -> Vec<AnyElement> {
    let info = move || pet.with(|p| p.as_ref().and_then(|p| p.pet.clone()));
    let hero = view()
        .w_full()
        .items_center()
        .gap(px(4.0))
        .py(px(16.0))
        .child(talking_sprite(pet, hour))
        .child(
            TextToken::Title
                .apply(text(move || {
                    info().map_or_else(|| t!("Egg"), |i| pet_name(&i))
                }))
                .text_color(move || token("foreground"))
                .mt(px(8.0)),
        )
        .child(
            TextToken::Subhead
                .apply(text(move || match info() {
                    Some(i) => {
                        let kind = species_kind(&i.species);
                        let shiny = if i.traits.shiny {
                            format!(" · {}", t!("Shiny"))
                        } else {
                            String::new()
                        };
                        format!("{kind} · {}{shiny}", stage_name(i.stage))
                    }
                    None => t!(
                        "Tap it three times on Home to hatch it. It also hatches by itself when an agent finishes a task."
                    ),
                }))
                .text_color(move || token("muted-foreground")),
        );
    let mut out = vec![
        controls(pet, tell),
        section()
            .item(hero, Inset::Content)
            .test_id("settings-pet-hero")
            .into_element(),
    ];
    let has_pet = computed(move || pet.with(|p| p.as_ref().is_some_and(|p| p.pet.is_some())));
    let tell = tell.clone();
    out.push(
        when(
            move || has_pet.get(),
            move || {
                let draft = Rc::new(RefCell::new(None::<String>));
                let keep = {
                    let tell = tell.clone();
                    let draft = draft.clone();
                    move || {
                        if let Some(name) = draft.borrow_mut().take() {
                            tell(Setting::PetName(name).event());
                        }
                    }
                };
                let name = field(
                    t!("Nickname"),
                    text_input()
                        .default_value(move || info().map(|i| i.name).unwrap_or_default())
                        .placeholder(info().map(|i| species_name(&i.species)).unwrap_or_default())
                        .max_length(24)
                        .on_change({
                            let draft = draft.clone();
                            move |text| *draft.borrow_mut() = Some(text)
                        })
                        .on_blur(keep.clone())
                        .on_submit(keep),
                )
                .test_id("settings-pet-name");
                let now = (nsh_core::time::unix_ms() / 1000.0) as i64;
                let growing = section()
                    .header(t!("GROWING"))
                    .row(row(t!("Tasks together")).value_with(move || {
                        info()
                            .map(|i| i.tasks.to_string())
                            .unwrap_or_default()
                            .into()
                    }))
                    .row(row(t!("Days together")).value_with(move || {
                        info()
                            .map(|i| days_between(i.hatched_at, now).to_string())
                            .unwrap_or_default()
                            .into()
                    }))
                    .row(
                        row(String::new())
                            .title_with(move || match info().and_then(|i| i.next) {
                                Some(n) => t!("Next: %@", arg1 = stage_name(n.stage)).into(),
                                None => t!("Fully grown").into(),
                            })
                            .subtitle_with(move || match info().and_then(|i| i.next) {
                                Some(n) => {
                                    let days = (n.not_before - now).max(0).div_euclid(86_400)
                                        + i64::from(
                                            (n.not_before - now).rem_euclid(86_400) > 0
                                                && n.not_before > now,
                                        );
                                    let mut parts = Vec::new();
                                    if n.tasks_left > 0 {
                                        parts.push(crate::plural!(
                                            "%lld more tasks",
                                            n.tasks_left as i64
                                        ));
                                    }
                                    if days > 0 {
                                        parts.push(crate::plural!("%lld more days", days));
                                    }
                                    if parts.is_empty() {
                                        t!("It grows next time you see it").into()
                                    } else {
                                        parts.join(" · ").into()
                                    }
                                }
                                None => SharedString::default(),
                            }),
                    );
                let traits = section()
                    .header(t!("TRAITS"))
                    .row(row(t!("Fur")).value_with(move || {
                        info()
                            .map(|i| trait_word(&i.traits.fur))
                            .unwrap_or_default()
                            .into()
                    }))
                    .row(row(t!("Pattern")).value_with(move || {
                        info()
                            .map(|i| trait_word(&i.traits.pattern))
                            .unwrap_or_default()
                            .into()
                    }))
                    .row(row(t!("Eyes")).value_with(move || {
                        info()
                            .map(|i| trait_word(&i.traits.eyes))
                            .unwrap_or_default()
                            .into()
                    }))
                    .row(row(t!("Build")).value_with(move || {
                        info()
                            .map(|i| trait_word(&i.traits.size))
                            .unwrap_or_default()
                            .into()
                    }));
                let changes: Vec<Row> = info()
                    .map(|i| {
                        let mut rows: Vec<Row> = i
                            .history
                            .iter()
                            .rev()
                            .map(|c| {
                                row(t!("Grew up: %@", arg1 = stage_name(c.stage)))
                                    .subtitle(change_words(c))
                            })
                            .collect();
                        rows.extend(i.found.iter().filter_map(|f| found_words(f)).map(row));
                        let ago = match days_between(i.hatched_at, now) {
                            0 => t!("Today"),
                            days => crate::plural!("%lld days ago", days),
                        };
                        rows.push(row(t!("Hatched")).subtitle(ago));
                        rows
                    })
                    .unwrap_or_default();
                view()
                .w_full()
                .gap(px(24.0))
                .child(
                    section()
                        .item(name, Inset::Content)
                        .test_id("settings-pet-name-group"),
                )
                .child(growing)
                .child(traits)
                .child(
                    section()
                        .header(t!("CHANGES"))
                        .rows(changes)
                        .footer(t!(
                            "It's yours alone. iCloud keeps it the same on your iPhone and iPad."
                        ))
                        .test_id("settings-pet-changes"),
                )
                .into_element()
            },
        )
        .into_element(),
    );
    out
}

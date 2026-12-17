//! Settings › SSH Keys, Add Key and Select Key on a headless engine: what
//! the host posts shows (metadata only: no key material ever comes this
//! way), what the user does reaches the host, the system's alerts and
//! action sheets the pages show, the app's language and the identifiers
//! the device tests find.

mod common;

use common::{emit, hear, next, post, quiet, start, start_observing, wait_dialog, zh_hans};
use moshpit_ui::{
    screen::{Params, Screen},
    ssh_keys::{self, Avatar, Key, Keys, Notice},
};
use nsh_testing::DialogAnswer;
use serde_json::json;

fn key(id: &str, name: &str, avatar: Avatar) -> Key {
    Key {
        id: id.into(),
        name: name.into(),
        badge: if avatar == Avatar::SecureEnclave {
            "SE · P256".into()
        } else {
            "ED25519".into()
        },
        avatar,
        stale: false,
        fingerprint: format!("SHA256:{id}fingerprint"),
        hosts: vec!["m1-pro".into(), "nas".into()],
        unused_since: None,
        has_public_key: true,
        refused: None,
    }
}

fn keys(device: Vec<Key>, imported: Vec<Key>, deleting: Option<&str>) -> String {
    ssh_keys::Message::Keys(Keys {
        device,
        imported,
        missing: vec![],
        deleting: deleting.map(Into::into),
        notice: None,
    })
    .to_json()
}

fn laptop() -> Key {
    key("1A2B", "laptop", Avatar::Imported)
}

fn enclave() -> Key {
    key("SE01", "iPad", Avatar::SecureEnclave)
}

fn old_rsa() -> Key {
    Key {
        badge: "RSA-3072".into(),
        fingerprint: String::new(),
        stale: true,
        hosts: vec![],
        unused_since: Some("Mar 2026".into()),
        ..key("OLD1", "old box", Avatar::Gray)
    }
}

#[test]
fn the_keys_show_with_their_badges_fingerprints_and_hosts() {
    let (mut app, channel) = start(Screen::SshKeys, Params::default(), "ssh-keys");
    post(
        &mut app,
        &channel,
        &keys(vec![enclave()], vec![laptop(), old_rsa()], None),
    );
    app.wait_for("id:ssh-key-row-1A2B").unwrap();
    for text in [
        "SSH Keys",
        "THIS DEVICE · SECURE ENCLAVE",
        "IMPORTED",
        "iPad",
        "SE · P256",
        "laptop",
        "ED25519",
        "SHA256:1A2Bfingerprint",
        "Used for m1-pro, nas",
        "old box",
        "RSA-3072",
        "unused since Mar 2026",
        "Hardware-backed keys cannot be exported; Face ID protects signing when enabled.",
    ] {
        assert!(
            app.screen().shows(text),
            "{text}: {:?}",
            app.screen().texts()
        );
    }
    assert!(!app.screen().matches("id:ssh-keys-no-device").unwrap());
    assert!(!app.screen().matches("id:ssh-keys-no-imported").unwrap());
    channel.close();
}

/// A key's row says its badge right after its name: for a screen reader
/// it is what tells two keys apart (no one reads a fingerprint out).
#[test]
fn a_keys_row_says_its_badge_after_its_name() {
    let (mut app, channel) = start(Screen::SshKeys, Params::default(), "ssh-keys");
    post(
        &mut app,
        &channel,
        &keys(vec![enclave()], vec![laptop(), old_rsa()], None),
    );
    app.wait_for("id:ssh-key-row-1A2B").unwrap();
    for label in [
        "iPad, SE · P256, SHA256:SE01fingerprint, Used for m1-pro, nas",
        "laptop, ED25519, SHA256:1A2Bfingerprint, Used for m1-pro, nas",
        "old box, RSA-3072, unused since Mar 2026",
    ] {
        assert!(
            app.screen().matches(&format!("label:{label}")).unwrap(),
            "{label}"
        );
    }
    channel.close();
}

/// B780: a key the app can't sign in with — a brainpool key 1.0.8 took —
/// says so on its row in the app's language, where its fingerprint would
/// be, and its actions are Delete alone: there is no public key to copy.
#[test]
fn a_key_the_app_cant_sign_in_with_says_so_and_still_deletes() {
    let refused = Key {
        badge: "ECDSA".into(),
        fingerprint: String::new(),
        hosts: vec![],
        has_public_key: false,
        refused: Some("ECDSA brainpoolP256r1".into()),
        ..key("BP01", "router", Avatar::Imported)
    };
    let (mut app, channel) = start(Screen::SshKeys, Params::default(), "ssh-keys");
    app.answer_dialogs_myself();
    let told = hear(&channel);
    post(
        &mut app,
        &channel,
        &keys(vec![], vec![refused.clone()], None),
    );
    app.wait_for("id:ssh-key-row-BP01").unwrap();
    assert!(
        app.screen()
            .matches("label:router, ECDSA, Can't sign in with ECDSA brainpoolP256r1 keys yet")
            .unwrap()
    );
    app.press("id:ssh-key-row-BP01").unwrap();
    app.wait_for("id:confirm-sheet")
        .expect("the row's actions never showed");
    assert!(
        app.screen()
            .matches("id:confirm-sheet-action-confirm-delete")
            .unwrap()
    );
    assert!(app.screen().matches("id:confirm-sheet-cancel").unwrap());
    app.press("id:confirm-sheet-action-confirm-delete").unwrap();
    assert_eq!(next(&told), json!({"ev": "confirm-delete", "id": "BP01"}));
    quiet(&told);
    channel.close();

    let (mut app, channel) = start(Screen::SshKeys, zh_hans(), "ssh-keys");
    post(&mut app, &channel, &keys(vec![], vec![refused], None));
    app.wait_for("id:ssh-key-row-BP01").unwrap();
    assert!(
        app.screen()
            .shows("暂时还不能用 ECDSA brainpoolP256r1 密钥登录")
    );
    channel.close();
}

/// B781: keys whose private half isn't on this phone (restored from a
/// backup) have a group of their own, after the others, each saying so; a
/// press says why and offers Import Again… for an imported key, Delete for
/// either — one made in another device's Secure Enclave can't be moved.
/// The group isn't there while nothing is missing. In Chinese too.
#[test]
fn keys_not_on_this_iphone_say_so_and_offer_import_again() {
    let gone = Key {
        hosts: vec!["nas".into()],
        ..key("GONE", "work", Avatar::Imported)
    };
    let enclave = key("SE02", "old phone", Avatar::SecureEnclave);
    let page = |missing: Vec<Key>| {
        ssh_keys::Message::Keys(Keys {
            device: vec![],
            imported: vec![laptop()],
            missing,
            deleting: None,
            notice: None,
        })
        .to_json()
    };
    let (mut app, channel) = start(Screen::SshKeys, Params::default(), "ssh-keys");
    app.answer_dialogs_myself();
    let told = hear(&channel);
    post(&mut app, &channel, &page(vec![]));
    app.wait_for("id:ssh-key-row-1A2B").unwrap();
    assert!(
        !app.screen().matches("id:ssh-keys-missing").unwrap(),
        "nothing missing, no group"
    );
    post(
        &mut app,
        &channel,
        &page(vec![gone.clone(), enclave.clone()]),
    );
    app.wait_for("id:ssh-keys-missing").unwrap();
    assert!(app.screen().shows("NOT ON THIS DEVICE"));
    assert!(
        app.screen()
            .matches("label:work, ED25519, This key isn't on this device, Used for nas")
            .unwrap(),
        "{:?}",
        app.screen().texts()
    );
    app.press("id:ssh-key-row-GONE").unwrap();
    app.wait_for("id:confirm-sheet")
        .expect("the row's actions never showed");
    assert!(app.screen().shows("work"));
    assert!(app.screen().shows(
        "Keys stay on the device they were imported on. Import it again or delete this entry."
    ));
    assert!(
        app.screen()
            .matches("id:confirm-sheet-action-import-again")
            .unwrap()
    );
    assert!(
        app.screen()
            .matches("id:confirm-sheet-action-confirm-delete")
            .unwrap()
    );
    assert!(app.screen().matches("id:confirm-sheet-cancel").unwrap());
    app.press("id:confirm-sheet-action-import-again").unwrap();
    assert_eq!(next(&told), json!({"ev": "import-again", "id": "GONE"}));
    app.press("id:ssh-key-row-SE02").unwrap();
    app.wait_for("id:confirm-sheet").unwrap();
    assert!(app.screen().shows(
        "This key was made in another device's Secure Enclave and can't be moved. Delete it and make a new one."
    ));
    assert!(
        !app.screen()
            .matches("id:confirm-sheet-action-import-again")
            .unwrap_or(false)
    );
    assert!(
        app.screen()
            .matches("id:confirm-sheet-action-confirm-delete")
            .unwrap()
    );
    app.press("id:confirm-sheet-action-confirm-delete").unwrap();
    assert_eq!(next(&told), json!({"ev": "confirm-delete", "id": "SE02"}));
    quiet(&told);
    channel.close();

    let (mut app, channel) = start(Screen::SshKeys, zh_hans(), "ssh-keys");
    post(&mut app, &channel, &page(vec![gone]));
    app.wait_for("id:ssh-keys-missing").unwrap();
    assert!(
        app.screen().shows("这台设备上没有这把密钥"),
        "{:?}",
        app.screen().texts()
    );
    channel.close();
}

/// R10 (§8): an empty group has the button that fills it — Generate key
/// for this device, Import key for the imported — and each opens Add Key
/// on its method.
#[test]
fn an_empty_group_has_the_button_that_fills_it() {
    let (mut app, channel) = start(Screen::SshKeys, Params::default(), "ssh-keys");
    let told = hear(&channel);
    post(&mut app, &channel, &keys(vec![], vec![], None));
    app.wait_for("id:ssh-keys-no-device").unwrap();
    assert!(app.screen().shows("No device key yet"));
    assert!(app.screen().shows("No imported keys"));
    assert!(app.screen().matches("label:Generate key").unwrap());
    app.press("id:ssh-keys-generate").unwrap();
    assert_eq!(next(&told), json!({"ev": "add", "method": "generate"}));
    app.press("id:ssh-keys-import").unwrap();
    assert_eq!(next(&told), json!({"ev": "add", "method": "import"}));
    post(&mut app, &channel, &keys(vec![], vec![laptop()], None));
    app.wait_for("id:ssh-key-row-1A2B").unwrap();
    assert!(!app.screen().matches("id:ssh-keys-no-imported").unwrap());
    assert!(!app.screen().matches("id:ssh-keys-import").unwrap());
    assert!(app.screen().matches("id:ssh-keys-generate").unwrap());
    quiet(&told);
    channel.close();
}

#[test]
fn a_keys_row_opens_its_actions_in_the_action_sheet() {
    let (mut app, channel) = start(Screen::SshKeys, Params::default(), "ssh-keys");
    app.answer_dialogs_myself();
    let told = hear(&channel);
    post(
        &mut app,
        &channel,
        &keys(vec![], vec![laptop(), old_rsa()], None),
    );
    app.wait_for("id:ssh-key-row-1A2B").unwrap();
    app.press("id:ssh-keys-add").unwrap();
    assert_eq!(next(&told), json!({"ev": "add"}));
    app.press("id:ssh-keys-done").unwrap();
    assert_eq!(next(&told), json!({"ev": "done"}));
    assert!(app.screen().matches("label:Add Key").unwrap());
    // A press opens the key's four actions; a key without a fingerprint
    // has no Copy Fingerprint.
    app.press("id:ssh-key-row-1A2B").unwrap();
    app.wait_for("id:confirm-sheet")
        .expect("the row's actions never showed");
    assert!(app.screen().shows("laptop"));
    for id in [
        "id:confirm-sheet-action-copy-public-key",
        "id:confirm-sheet-action-copy-fingerprint",
        "id:confirm-sheet-action-share-public-key",
        "id:confirm-sheet-action-confirm-delete",
        "id:confirm-sheet-cancel",
    ] {
        assert!(app.screen().matches(id).unwrap(), "missing {id}");
    }
    app.press("id:confirm-sheet-action-copy-fingerprint")
        .unwrap();
    assert_eq!(next(&told), json!({"ev": "copy-fingerprint", "id": "1A2B"}));
    app.wait_for("text:Fingerprint copied").unwrap();
    app.press("id:ssh-key-row-OLD1").unwrap();
    app.wait_for("id:confirm-sheet").unwrap();
    assert!(
        !app.screen()
            .matches("id:confirm-sheet-action-copy-fingerprint")
            .unwrap_or(false)
    );
    app.press("id:confirm-sheet-action-confirm-delete").unwrap();
    assert_eq!(next(&told), json!({"ev": "confirm-delete", "id": "OLD1"}));
    quiet(&told);
    channel.close();
}

/// R10 (§8): the delete the host asks about is the system's alert
/// (`alert_dialog`), once for each time it asks.
#[test]
fn a_delete_asks_in_the_system_alert() {
    let (mut app, channel) = start(Screen::SshKeys, Params::default(), "ssh-keys");
    let told = hear(&channel);
    post(
        &mut app,
        &channel,
        &keys(vec![], vec![laptop()], Some("1A2B")),
    );
    app.wait_for("id:confirm-sheet")
        .expect("the delete never asked");
    assert!(app.screen().shows("Delete laptop?"));
    assert!(
        app.screen()
            .texts()
            .iter()
            .any(|t| t.starts_with("Its private key is erased"))
    );
    assert!(
        app.screen()
            .matches("id:confirm-sheet-action-delete")
            .unwrap()
    );
    assert!(app.screen().matches("id:confirm-sheet-cancel").unwrap());
    app.press("id:confirm-sheet-cancel").unwrap();
    assert_eq!(next(&told), json!({"ev": "cancel-delete"}));
    post(
        &mut app,
        &channel,
        &keys(vec![], vec![laptop()], Some("1A2B")),
    );
    app.wait_for("id:confirm-sheet")
        .expect("a second ask never showed");
    // The host saying the same again before it heard asks nothing more.
    post(
        &mut app,
        &channel,
        &keys(vec![], vec![laptop()], Some("1A2B")),
    );
    app.press("id:confirm-sheet-action-delete").unwrap();
    assert_eq!(next(&told), json!({"ev": "delete", "id": "1A2B"}));
    assert!(!app.screen().matches("id:confirm-sheet").unwrap_or(false));
    // About a key that is gone, nothing asks.
    post(&mut app, &channel, &keys(vec![], vec![], Some("1A2B")));
    assert!(!app.screen().matches("id:confirm-sheet").unwrap_or(false));
    quiet(&told);
    channel.close();
}

/// B232: a key a saved connection still signs in with isn't deleted, and
/// the host says so — in the system's alert, its words, with one way out.
#[test]
fn the_notice_the_host_sends_when_a_key_stays() {
    let (mut app, channel) = start(Screen::SshKeys, Params::default(), "ssh-keys");
    app.answer_dialogs_myself();
    let told = hear(&channel);
    let message = ssh_keys::Message::Keys(Keys {
        device: vec![],
        imported: vec![laptop()],
        missing: vec![],
        deleting: None,
        notice: Some(Notice {
            title: "Key in use".into(),
            message: "Connections using it: pi and nas. Choose another key for them first, then delete this one.".into(),
        }),
    })
    .to_json();
    post(&mut app, &channel, &message);
    assert!(wait_dialog(&mut app), "the notice never showed");
    let alert = app.pending_dialog().cloned().unwrap();
    assert_eq!(alert.title.as_deref(), Some("Key in use"));
    assert_eq!(
        alert.message.as_deref(),
        Some(
            "Connections using it: pi and nas. Choose another key for them first, then delete this one."
        )
    );
    // Nothing to delete from here: only the way out.
    assert_eq!(common::dialog_buttons(&alert), ["OK"]);
    app.answer_dialog(DialogAnswer::Press("OK".into())).unwrap();
    assert_eq!(next(&told), json!({"ev": "dismiss-notice"}));
    quiet(&told);
    channel.close();
}

#[test]
fn the_keys_page_speaks_the_apps_language() {
    let (mut app, channel) = start(Screen::SshKeys, zh_hans(), "ssh-keys");
    post(&mut app, &channel, &keys(vec![], vec![old_rsa()], None));
    app.wait_for("id:ssh-key-row-OLD1").unwrap();
    for text in [
        "SSH 密钥",
        "完成",
        "本机 · SECURE ENCLAVE",
        "自 Mar 2026 起未使用",
        "还没有设备密钥",
        "生成密钥",
    ] {
        assert!(
            app.screen().shows(text),
            "{text}: {:?}",
            app.screen().texts()
        );
    }
    channel.close();
}

// --- Select Key -------------------------------------------------------------

mod picker {
    use super::*;
    use moshpit_ui::key_picker::{self, Picker, PickerKey};

    fn picker(keys: Vec<PickerKey>, selected: Option<&str>) -> String {
        key_picker::Message::Keys(Picker {
            keys,
            selected: selected.map(Into::into),
        })
        .to_json()
    }

    fn saved(id: &str, name: &str, refused: Option<&str>) -> PickerKey {
        PickerKey {
            id: id.into(),
            name: name.into(),
            badge: "ED25519".into(),
            refused: refused.map(Into::into),
            missing: false,
            has_public_key: true,
        }
    }

    /// A saved key's copy button hands the host its id to copy the public
    /// key for, says so, and leaves the pick alone; a key with no public
    /// key has none.
    #[test]
    fn a_saved_keys_public_key_copies_from_its_row() {
        let (mut app, channel) = start(Screen::KeyPicker, Params::default(), "key-picker");
        let told = hear(&channel);
        let bare = PickerKey {
            has_public_key: false,
            ..saved("b", "bare", None)
        };
        post(
            &mut app,
            &channel,
            &picker(vec![saved("a", "laptop", None), bare], Some("a")),
        );
        app.wait_for("id:key-picker-copy-a").unwrap();
        assert!(app.screen().id("id:key-picker-copy-b").is_err());
        app.press("id:key-picker-copy-a").unwrap();
        assert_eq!(next(&told), json!({"ev": "copy-public-key", "id": "a"}));
        quiet(&told);
        assert!(
            app.screen().shows("Public key copied"),
            "{:?}",
            app.screen().texts()
        );
        assert!(app.screen().selected("id:key-picker-key-a").unwrap());
        channel.close();
    }

    /// B781: a key whose private half isn't on this phone says so and can't
    /// be picked — unless it is the one the connection already has.
    #[test]
    fn a_key_not_on_this_iphone_says_so_and_cant_be_picked() {
        let (mut app, channel) = start(Screen::KeyPicker, Params::default(), "key-picker");
        let told = hear(&channel);
        let gone = PickerKey {
            missing: true,
            ..saved("g", "work", None)
        };
        post(
            &mut app,
            &channel,
            &picker(vec![saved("a", "laptop", None), gone.clone()], None),
        );
        app.wait_for("id:key-picker-key-g").unwrap();
        assert!(app.screen().shows("This key isn't on this device"));
        let _ = app.press("id:key-picker-key-g");
        quiet(&told);
        post(&mut app, &channel, &picker(vec![gone], Some("g")));
        app.wait_for("id:key-picker-key-g").unwrap();
        app.press("id:key-picker-key-g").unwrap();
        assert_eq!(next(&told), json!({"ev": "select", "id": "g"}));
        channel.close();
    }

    #[test]
    fn the_saved_keys_the_pick_and_a_refused_key() {
        let (mut app, channel) = start(Screen::KeyPicker, Params::default(), "key-picker");
        let told = hear(&channel);
        post(
            &mut app,
            &channel,
            &picker(
                vec![
                    saved("a", "laptop", None),
                    saved("b", "old p384", Some("ECDSA P-384")),
                ],
                Some("a"),
            ),
        );
        app.wait_for("id:key-picker-key-a").unwrap();
        for text in [
            "Select Key",
            "SAVED KEYS",
            "laptop",
            "ED25519",
            "old p384",
            "Can't sign in with ECDSA P-384 keys yet",
            "OR",
            "Paste a PEM instead…",
            "Enter a private key by hand",
        ] {
            assert!(
                app.screen().shows(text),
                "{text}: {:?}",
                app.screen().texts()
            );
        }
        assert!(app.screen().selected("id:key-picker-key-a").unwrap());
        assert!(!app.screen().selected("id:key-picker-paste-pem").unwrap());
        // A refused key can't be picked.
        let _ = app.press("id:key-picker-key-b");
        quiet(&told);
        app.press("id:key-picker-paste-pem").unwrap();
        assert_eq!(next(&told), json!({"ev": "select", "id": null}));
        app.press("id:key-picker-key-a").unwrap();
        assert_eq!(next(&told), json!({"ev": "select", "id": "a"}));
        app.press("id:key-picker-add").unwrap();
        assert_eq!(next(&told), json!({"ev": "add"}));
        app.press("id:key-picker-cancel").unwrap();
        assert_eq!(next(&told), json!({"ev": "cancel"}));
        // The paste row is the pick when no key is.
        post(
            &mut app,
            &channel,
            &picker(vec![saved("a", "laptop", None)], None),
        );
        assert!(app.screen().selected("id:key-picker-paste-pem").unwrap());
        assert!(!app.screen().selected("id:key-picker-key-a").unwrap());
        channel.close();
    }

    #[test]
    fn no_keys_offers_to_make_one() {
        let (mut app, channel) = start(Screen::KeyPicker, Params::default(), "key-picker");
        let told = hear(&channel);
        post(&mut app, &channel, &picker(vec![], None));
        app.wait_for("id:key-picker-empty-generate").unwrap();
        assert!(app.screen().shows("No keys yet"));
        assert!(app.screen().shows("Generate key"));
        app.press("id:key-picker-empty-generate").unwrap();
        assert_eq!(next(&told), json!({"ev": "add"}));
        channel.close();
    }

    #[test]
    fn the_picker_speaks_the_apps_language() {
        let (mut app, channel) = start(Screen::KeyPicker, zh_hans(), "key-picker");
        post(&mut app, &channel, &picker(vec![], None));
        app.wait_for("id:key-picker-empty-generate").unwrap();
        for text in ["选择密钥", "取消", "手动粘贴私钥…"] {
            assert!(
                app.screen().shows(text),
                "{text}: {:?}",
                app.screen().texts()
            );
        }
        channel.close();
    }
}

// --- Add Key ----------------------------------------------------------------

mod add {
    use super::*;
    use moshpit_ui::add_key::{self, AddKey, Algorithm, Method, Pem};

    fn form() -> AddKey {
        AddKey {
            method: Method::Generate,
            algorithm: Algorithm::Ed25519,
            require_face_id: true,
            secure_enclave: false,
            pem: Pem {
                empty: true,
                encrypted: false,
            },
            name: String::new(),
            comment: String::new(),
            public_line: String::new(),
            fields: 1,
            can_submit: false,
            working: false,
            fingerprint: None,
            error: None,
            again: false,
        }
    }

    fn post_form(
        app: &mut nsh_testing::Headless,
        channel: &moshpit_ui::channel::Channel,
        form: AddKey,
    ) {
        post(app, channel, &add_key::Message::AddKey(form).to_json());
    }

    #[test]
    fn generate_shows_its_groups_and_the_controls_carry_the_form() {
        let (mut app, channel, natives) =
            start_observing(Screen::AddKey, Params::default(), "add-key");
        let told = hear(&channel);
        post_form(&mut app, &channel, form());
        app.wait_for("id:add-key-name").unwrap();
        for text in [
            "Add Key",
            "KEY DETAILS",
            "Name",
            "Algorithm",
            "ED25519",
            "Comment",
            "PROTECTION",
            "Require Face ID",
            "Store in Secure Enclave",
            "Generate",
        ] {
            assert!(
                app.screen().shows(text),
                "{text}: {:?}",
                app.screen().texts()
            );
        }
        // No phantom placeholder fingerprint row before a key exists.
        assert!(!app.screen().matches("id:add-key-fingerprint").unwrap());
        let method = natives.find("moshpit/segmented", "add-key-method").unwrap();
        assert_eq!(natives.prop(method, "selected"), Some(json!(0)));
        let face_id = natives.find("moshpit/switch", "add-key-face-id").unwrap();
        assert_eq!(natives.prop(face_id, "on"), Some(json!(true)));
        // B602: no BIND TO HOSTS — a label stored on the key that bound
        // nothing, which SSH Keys then showed as the hosts it is used for.
        assert!(!app.screen().shows("BIND TO HOSTS"));
        assert!(app.screen().id("id:add-key-host-nas").is_err());
        // Generate waits for the host's word.
        assert!(!app.screen().enabled("id:add-key-submit").unwrap());
        post_form(
            &mut app,
            &channel,
            AddKey {
                can_submit: true,
                ..form()
            },
        );
        assert!(app.screen().enabled("id:add-key-submit").unwrap());
        app.press("id:add-key-submit").unwrap();
        assert_eq!(next(&told), json!({"ev": "submit"}));
        emit(&mut app, face_id, "change", json!(false));
        assert_eq!(
            next(&told),
            json!({"ev": "set", "key": "requireFaceID", "value": false})
        );
        let algorithm = natives.find("moshpit/menu", "add-key-algorithm").unwrap();
        emit(&mut app, algorithm, "select", json!("rsa"));
        assert_eq!(next(&told), json!({"ev": "algorithm", "value": "rsa"}));
        emit(&mut app, method, "change", json!(1));
        assert_eq!(next(&told), json!({"ev": "method", "value": "import"}));
        app.type_text("id:add-key-name-input", "work").unwrap();
        let named = next(&told);
        assert_eq!(named["ev"], json!("name"));
        app.press("id:add-key-cancel").unwrap();
        // What typing told is drained; the next is the cancel.
        let mut last = next(&told);
        while last["ev"] == json!("name") {
            last = next(&told);
        }
        assert_eq!(last, json!({"ev": "cancel"}));
        channel.close();
    }

    #[test]
    fn import_lays_out_the_hosts_editor_and_asks_for_a_passphrase_when_needed() {
        let (mut app, channel, natives) =
            start_observing(Screen::AddKey, Params::default(), "add-key");
        let told = hear(&channel);
        post_form(
            &mut app,
            &channel,
            AddKey {
                method: Method::Import,
                ..form()
            },
        );
        app.wait_for("id:add-key-import-file").unwrap();
        assert!(app.screen().shows("PRIVATE KEY"));
        assert!(app.screen().shows("-----BEGIN OPENSSH PRIVATE KEY-----"));
        assert!(
            app.screen().shows("Import"),
            "the bar's title follows the method"
        );
        assert_eq!(natives.count("moshpit/key-pem"), 1, "the host's editor");
        assert_eq!(natives.count("moshpit/key-passphrase"), 0);
        assert!(
            app.screen().shows("Private key"),
            "the editor's visible label"
        );
        assert!(app.screen().shows(
            "Paste an OpenSSH or PEM private key; the public key and fingerprint come from it, so the public key line is optional."
        ));
        // A key behind a passphrase: its field, the other footer, no placeholder.
        post_form(
            &mut app,
            &channel,
            AddKey {
                method: Method::Import,
                pem: Pem {
                    empty: false,
                    encrypted: true,
                },
                ..form()
            },
        );
        assert_eq!(natives.count("moshpit/key-passphrase"), 1);
        assert!(!app.screen().shows("-----BEGIN OPENSSH PRIVATE KEY-----"));
        assert_eq!(natives.count("moshpit/key-passphrase"), 1);
        assert!(app.screen().shows("Passphrase"), "the secret field's label");
        assert!(app.screen().shows(
            "This key is protected by a passphrase. It's used once, to unlock the key here; from then on the Keychain protects it, behind Face ID when required."
        ));
        app.press("id:add-key-import-file").unwrap();
        assert_eq!(
            next(&told),
            json!({"ev": "import-file", "target": "private"})
        );
        app.press("id:add-key-import-public").unwrap();
        assert_eq!(
            next(&told),
            json!({"ev": "import-file", "target": "public"})
        );
        channel.close();
    }

    /// B781: Import Again brings a key's private half back into its own
    /// record, which keeps its name: the form is the private key alone — no
    /// Generate or Import to pick, no name or comment to give.
    #[test]
    fn import_again_asks_for_the_private_key_alone() {
        let (mut app, channel, natives) =
            start_observing(Screen::AddKey, Params::default(), "add-key");
        post_form(
            &mut app,
            &channel,
            AddKey {
                method: Method::Import,
                name: "work".into(),
                again: true,
                ..form()
            },
        );
        app.wait_for("id:add-key-import-file").unwrap();
        assert_eq!(natives.count("moshpit/key-pem"), 1, "the host's editor");
        assert!(app.screen().shows("PRIVATE KEY"));
        assert!(
            !app.screen().shows("KEY DETAILS"),
            "{:?}",
            app.screen().texts()
        );
        assert!(!app.screen().matches("id:add-key-name").unwrap());
        assert!(!app.screen().matches("id:add-key-method").unwrap());
        channel.close();
    }

    #[test]
    fn a_file_picked_for_the_public_line_reaches_its_field() {
        let (mut app, channel) = start(Screen::AddKey, Params::default(), "add-key");
        post_form(
            &mut app,
            &channel,
            AddKey {
                method: Method::Import,
                ..form()
            },
        );
        app.wait_for("id:add-key-public-line-input").unwrap();
        post_form(
            &mut app,
            &channel,
            AddKey {
                method: Method::Import,
                public_line: "ssh-ed25519 AAAA laptop".into(),
                fields: 2,
                ..form()
            },
        );
        assert_eq!(
            app.screen()
                .input_text("id:add-key-public-line-input")
                .unwrap(),
            Some("ssh-ed25519 AAAA laptop")
        );
        channel.close();
    }

    #[test]
    fn a_passphrase_coming_and_going_keeps_what_was_typed() {
        let (mut app, channel, natives) =
            start_observing(Screen::AddKey, Params::default(), "add-key");
        post_form(
            &mut app,
            &channel,
            AddKey {
                method: Method::Import,
                ..form()
            },
        );
        app.wait_for("id:add-key-public-line-input").unwrap();
        app.type_text("id:add-key-public-line-input", "ssh-ed25519 AAAA typed")
            .unwrap();
        let editor = natives.only("moshpit/key-pem").unwrap();
        // The host's editor says the pasted key needs a passphrase.
        post_form(
            &mut app,
            &channel,
            AddKey {
                method: Method::Import,
                pem: Pem {
                    empty: false,
                    encrypted: true,
                },
                ..form()
            },
        );
        assert_eq!(natives.count("moshpit/key-passphrase"), 1);
        assert_eq!(
            app.screen()
                .input_text("id:add-key-public-line-input")
                .unwrap(),
            Some("ssh-ed25519 AAAA typed"),
            "the field is not made again"
        );
        assert_eq!(
            natives.only("moshpit/key-pem"),
            Some(editor),
            "nor is the host's editor (it would drop the keyboard)"
        );
        channel.close();
    }

    /// A security key (Hardware) is not offered: the page shows Generate.
    /// Why a key could not be made comes in the system's alert, once.
    #[test]
    fn hardware_shows_as_generate_and_errors_come_as_an_alert() {
        let (mut app, channel, natives) =
            start_observing(Screen::AddKey, Params::default(), "add-key");
        app.answer_dialogs_myself();
        let told = hear(&channel);
        post_form(
            &mut app,
            &channel,
            AddKey {
                method: Method::Hardware,
                ..form()
            },
        );
        app.wait_for("id:add-key-name").unwrap();
        let method = natives.find("moshpit/segmented", "add-key-method").unwrap();
        assert_eq!(natives.prop(method, "selected"), Some(json!(0)));
        post_form(
            &mut app,
            &channel,
            AddKey {
                error: Some("Unsupported: DSA keys".into()),
                ..form()
            },
        );
        assert!(wait_dialog(&mut app), "the error never showed");
        let alert = app.pending_dialog().cloned().unwrap();
        assert_eq!(alert.title.as_deref(), Some("Key error"));
        assert_eq!(alert.message.as_deref(), Some("Unsupported: DSA keys"));
        app.answer_dialog(DialogAnswer::Press("OK".into())).unwrap();
        assert_eq!(next(&told), json!({"ev": "dismiss-error"}));
        // The host's post before it heard the OK says nothing again.
        post_form(
            &mut app,
            &channel,
            AddKey {
                error: Some("Unsupported: DSA keys".into()),
                ..form()
            },
        );
        assert!(app.pending_dialog().is_none());
        channel.close();
    }

    #[test]
    fn add_key_speaks_the_apps_language() {
        let (mut app, channel) = start(Screen::AddKey, zh_hans(), "add-key");
        post_form(&mut app, &channel, form());
        app.wait_for("id:add-key-name").unwrap();
        for text in ["添加密钥", "生成", "需要 Face ID"] {
            assert!(
                app.screen().shows(text),
                "{text}: {:?}",
                app.screen().texts()
            );
        }
        channel.close();
    }
}

// --- Dynamic Type -------------------------------------------------------------

#[test]
fn the_keys_pages_follow_dynamic_type() {
    use moshpit_ui::ui::typography::TextToken;
    let (mut app, channel) = start(Screen::SshKeys, Params::default(), "ssh-keys");
    post(
        &mut app,
        &channel,
        &keys(vec![enclave()], vec![laptop(), old_rsa()], None),
    );
    app.wait_for("id:ssh-key-row-1A2B").unwrap();
    let size = |app: &nsh_testing::Headless, selector: &str| {
        app.screen().span_style(selector).unwrap().font_size.0
    };
    // A key's name is a row's title (body), its fingerprint the row's
    // subtitle (mono subhead), each the type scale's at the text size.
    for scale in [1.0, 23.0 / 17.0] {
        app.set_environment("size", |env| env.font_scale = scale)
            .unwrap();
        assert_eq!(size(&app, "text:laptop"), TextToken::Body.size(scale));
        assert_eq!(
            size(&app, "text:SHA256:1A2Bfingerprint"),
            TextToken::MonoSubhead.size(scale)
        );
    }
    assert_eq!(size(&app, "text:SSH Keys"), 21.0, "the bar's title");
    app.set_environment("AX5", |env| env.font_scale = 53.0 / 17.0)
        .unwrap();
    assert!(app.screen().matches("id:ssh-key-row-1A2B").unwrap());
    assert_eq!(size(&app, "text:SSH Keys"), 21.0, "and no further");
    channel.close();
}

/// Where the text `words` starts, in the root's points.
fn text_x(app: &common::App, words: &str) -> f32 {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find_map(|n| {
            n.text
                .as_ref()
                .filter(|t| t.text.text == words)
                .map(|t| t.content.origin.x.0)
        })
        .unwrap_or_else(|| panic!("no text {words:?}"))
}

/// The left edge of the view with test id `id`.
fn left(app: &common::App, id: &str) -> f32 {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|n| n.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("no view {id}"))
        .bounds
        .origin
        .x
        .0
}

/// An empty group is a row of its card: its symbol in the row's leading
/// lane, its words where a key's name starts, not against the card's edge.
#[test]
fn an_empty_group_lines_up_with_the_keys_rows() {
    let (mut app, channel) = start(Screen::SshKeys, Params::default(), "ssh-keys");
    post(&mut app, &channel, &keys(vec![], vec![laptop()], None));
    app.wait_for("id:ssh-keys-no-device").unwrap();
    app.wait_for("id:ssh-key-row-1A2B").unwrap();
    let card = left(&app, "ssh-keys-no-device");
    assert_eq!(
        text_x(&app, "No device key yet"),
        text_x(&app, "laptop"),
        "the empty group's words start where a key's name does"
    );
    assert!(
        text_x(&app, "No device key yet") - card >= 16.0 + 28.0,
        "past the row's padding and its leading lane"
    );
    channel.close();
}

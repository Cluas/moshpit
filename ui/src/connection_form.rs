//! Home › Add connection and Edit connection
//! (`docs/nsh/UI-DESIGN.md` §6.5, R9): the form a saved host is made and
//! edited with, in Home's sheet, on the redesign's components (`crate::ui`:
//! [`Section`](crate::ui::section::Section), [`Field`](crate::ui::field::Field),
//! [`SecretField`](crate::ui::field::SecretField), the switch, segmented
//! control and select). Its model ([`FormState`], [`Secrets`],
//! [`Field`]) predates the redesign, which changed how it looks, not what it keeps.
//!
//! The host owns the draft and the saving: it posts what the form starts
//! from ([`Message`]): `{"op": "form", …}` ([`FormState`]), when the page is
//! made and when something it owns changes (a key picked in the key
//! picker). The page tells it each edit as it is made, `{"ev": "set",
//! "key": …, "value": …}` ([`Field`]), so the draft it keeps is the page's
//! (a page made again starts from it, G5's third rule); `{"ev":
//! "pick-key"}` opens the key picker, `{"ev": "save"}` saves the draft
//! through the app's connection store and keychain, `{"ev": "cancel"}`
//! closes the sheet, and, editing, `{"ev": "delete"}` asks to delete the
//! connection (the host confirms). A text field keeps its own text once
//! made: the host never writes over what is being typed.
//!
//! The password and the pasted private key never come here (NSH-GAPS #11,
//! as Add Key's key material): they are typed into the host's own views,
//! laid out by this page (`moshpit/connection-password`, a secure
//! `UITextField`, through [`SecretField`](crate::ui::field::SecretField),
//! and `moshpit/connection-pem`, a `UITextView`), which keep what is typed
//! in the host's draft. What the page knows of them is [`Secrets`]: whether
//! each holds anything, which the host's view says as it changes (its
//! `filled` event), and whether the connection edited keeps one already —
//! the password field shows that as "Saved", and "Replaces saved" once
//! something is typed over it.
//!
//! Every field has a visible label (pain point 7). Save needs a name, a
//! host, ports that are ports ([`port`]) and something to sign in with
//! ([`can_save`]); it stays disabled until then. A field says what is wrong
//! with it — "Required", or what a port must be — once it is left, never
//! while it is typed in. Return moves from Name to Host, Port and User,
//! and from the proxy's host to its port.
//!
//! The sections are §6.5's: CONNECTION, SIGN IN, MOSH, PROXY, ADVANCED,
//! and Delete connection… when editing; each long explanation of today's
//! form is one line. JUMP HOST (F1), before MOSH, picks another saved
//! connection to reach this host through (`ssh -J`): with one picked,
//! mosh is off and says why (its UDP can't take the way) and PROXY goes
//! (the jump host's own proxy applies to its leg). A connection others go
//! through can't pick one (one hop): its row is off and names them. The
//! picker's last option, "New connection…", asks the host for a second
//! form on top (`{"ev": "new-jump"}`; [`FormState::nested`]: no JUMP HOST
//! section, no Delete, "Jump host only" on) that the host answers by
//! picking what it saved; with one picked, "Edit …" asks for the same form
//! on it (`{"ev": "edit-jump", "id": …}`). "Jump host only" keeps a
//! connection off Home and in the pickers. The identifiers UI tests know stay (`save-connection`,
//! `toggle-use-mosh`, `key-picker-row`, `private-key-editor`,
//! `multiplexer-picker`, `connection-form-password`); a field is
//! `connection-form-<name>`, its control `-input`, its label `-label`, its
//! error `-error`.
//!
//! It draws in either appearance (`Params::light`); the app asks for dark
//! until R18.

use std::{rc::Rc, sync::Arc};

use nsh_core::{color::Rgba, prelude::*};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    channel::{self, Channel},
    face,
    nav_bar::{self, BarMetrics},
    screen::Screen,
    settings::PredictMode,
    theme::hex_string,
    ui::{
        button::{Size, Variant, button},
        control::{option, segmented, select, switch},
        feedback::{separator, touch_target},
        field::{FieldLayout, SecretShown, field, number_input, remount, secret_field, text_input},
        notice::{BannerTone, banner},
        page,
        row::{PADDING_X, Row, RowTone, row},
        section::{Inset, section},
        tokens::{number, token},
        typography::{TextToken, eyebrow},
    },
};

/// How the host signs in: a password, or an SSH key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Auth {
    #[default]
    Password,
    Key,
}

/// The multiplexer a connection attaches (`Multiplexer`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mux {
    None,
    #[default]
    Tmux,
    Herdr,
}

impl Mux {
    /// All three, in the menu's order.
    pub const ALL: [Mux; 3] = [Mux::None, Mux::Tmux, Mux::Herdr];

    pub fn id(self) -> &'static str {
        match self {
            Mux::None => "none",
            Mux::Tmux => "tmux",
            Mux::Herdr => "herdr",
        }
    }

    fn label(self) -> String {
        match self {
            Mux::None => t!("None"),
            Mux::Tmux => "tmux".to_owned(),
            Mux::Herdr => "herdr".to_owned(),
        }
    }

    fn subtitle(self) -> String {
        match self {
            Mux::None => t!("Single shell, no session persistence"),
            Mux::Tmux => t!("Mature, already on nearly every host"),
            Mux::Herdr => t!("Built for coding agents — agent status needs no hooks"),
        }
    }
}

/// The SSH key a connection signs in with, as its row names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyChoice {
    pub id: String,
    /// "name · badge".
    pub label: String,
}

/// The draft the form shows (`AddConnectionView`'s state).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct FormState {
    /// Editing a saved connection (else adding one).
    pub editing: bool,
    pub name: String,
    pub host: String,
    pub port: String,
    pub username: String,
    pub auth: Auth,
    /// What the host's password and private key fields hold, as far as
    /// the page may know.
    pub secrets: Secrets,
    /// The managed key picked; none: paste a PEM.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KeyChoice>,
    pub mosh: bool,
    /// The UDP port range from Settings, as the row shows it.
    pub udp_range: String,
    /// The same range as numbers, for the forwarding rule; `[0, 0]`
    /// (unset) reads as mosh's own 60000–61000.
    #[serde(default)]
    pub udp_ports: [i64; 2],
    /// How mosh reaches the host through a jump host (nothing: SSH).
    #[serde(default)]
    pub jump_route: JumpRoute,
    pub predict_mode: ConnectionPredict,
    pub mosh_server_path: String,
    pub socks: bool,
    pub socks_host: String,
    pub socks_port: String,
    pub mux: Mux,
    pub tmux_path: String,
    pub herdr_path: String,
    /// The emoji the host's mark shows in place of its key's face (§4.13),
    /// as typed; empty: the face. Saved only when it is one ([`emoji`]).
    #[serde(default)]
    pub emoji: String,
    /// The other saved connections, to warn of one this would duplicate
    /// ([`duplicate`], B532).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<Other>,
    /// The connection edited names a password or pasted key of its own
    /// that isn't on this device (B782): its field says so and takes the
    /// keyboard. Nothing is kept then (`secrets`' stored flags are off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<Missing>,
    /// The saved connection this one goes through (its id; F1); empty:
    /// straight to its host.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub via: String,
    /// What it may go through (the host's, at message time): the other
    /// saved connections that reach their hosts directly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub via_choices: Vec<ViaChoice>,
    /// What the connections that go through this one are called: a jump
    /// host goes straight to its own host, so this one can't pick one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub via_users: Vec<String>,
    /// Made only to be gone through: Home doesn't list it, the "Connect
    /// via" pickers do.
    #[serde(default, skip_serializing_if = "is_false")]
    pub jump_only: bool,
    /// This form is the "New Jump Host" one, opened on top of another
    /// form: it has no JUMP HOST section (one hop is the limit) and no
    /// Delete.
    #[serde(default, skip_serializing_if = "is_false")]
    pub nested: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The picker's last option: a jump host made on the spot. Picking it tells
/// the host (`{"ev": "new-jump"}`) and changes nothing in the draft.
pub const NEW_VIA: &str = "+new";

/// The secret a connection names that this device doesn't hold (B782): a
/// phone restored from a backup, or set up from another, has every
/// connection and none of their keychain items, which never leave the
/// device that saved them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Missing {
    /// The connection's name as saved (`user@host` with none).
    pub name: String,
    /// Its password, or the key pasted into it.
    pub secret: Auth,
}

impl Missing {
    /// What the field it is missing from says under it.
    pub fn words(&self) -> String {
        match self.secret {
            Auth::Password => t!(
                "The password for %@ isn't on this iPhone. Enter it again.",
                arg1 = self.name
            ),
            Auth::Key => t!(
                "The private key for %@ isn't on this iPhone. Paste it again.",
                arg1 = self.name
            ),
        }
    }
}

/// A saved connection this one can go through (F1), as the menu shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViaChoice {
    pub id: String,
    /// Its name ("bastion").
    pub name: String,
    /// `user@host`, under the name.
    pub detail: String,
}

/// Whether the draft goes through another connection (F1).
pub fn goes_through(state: &FormState) -> bool {
    !state.via.is_empty()
}

/// Another saved connection, as the form compares itself with it (B532).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Other {
    pub name: String,
    pub user: String,
    pub host: String,
    pub port: u16,
}

impl Other {
    /// What the form calls it: its name, or `user@host` when it has none,
    /// as the list does (`display_name`). An unnamed one was “” (B550).
    pub fn label(&self) -> String {
        if self.name.trim().is_empty() {
            format!("{}@{}", self.user.trim(), self.host.trim())
        } else {
            self.name.clone()
        }
    }
}

/// The saved connection this one would duplicate, and how (B532).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Duplicate {
    /// The same user, host and port as the one named: one host's two
    /// connections, which share its known host key.
    Address(String),
    /// Another connection has this name.
    Name(String),
}

impl Duplicate {
    /// What the form says: a warning, Save still saves.
    pub fn words(&self) -> String {
        match self {
            Duplicate::Address(name) => {
                t!("Same user, host and port as “%@”.", arg1 = name.as_str())
            }
            Duplicate::Name(name) => t!(
                "“%@” is already another connection's name.",
                arg1 = name.as_str()
            ),
        }
    }
}

/// The saved connection `state` would duplicate: one with the same user,
/// host (in any case) and port first, else one with the same name (in any
/// case), spaces round them ignored.
pub fn duplicate(state: &FormState) -> Option<Duplicate> {
    let host = state.host.trim();
    let user = state.username.trim();
    let address = port(&state.port, DEFAULT_PORT).and_then(|port| {
        (!host.is_empty())
            .then(|| {
                state.others.iter().find(|o| {
                    o.port == port
                        && o.user.trim() == user
                        && o.host.trim().eq_ignore_ascii_case(host)
                })
            })
            .flatten()
    });
    if let Some(other) = address {
        return Some(Duplicate::Address(other.label()));
    }
    let name = state.name.trim().to_lowercase();
    (!name.is_empty())
        .then(|| {
            state
                .others
                .iter()
                .find(|o| o.name.trim().to_lowercase() == name)
        })
        .flatten()
        .map(|other| Duplicate::Name(other.name.clone()))
}

/// The password and the private key, as far as the page may know: whether
/// there is one, never what it is (the host's fields hold the text).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Secrets {
    /// The password field holds a password.
    pub password: bool,
    /// The private key editor holds a key (more than white space).
    pub pem: bool,
    /// The connection edited keeps a password of its own, which saving
    /// with the field left empty keeps.
    pub stored_password: bool,
    /// The connection edited keeps a key it signs in with (one pasted into
    /// it, or the managed key still picked), which saving with no key
    /// picked or pasted keeps.
    pub stored_key: bool,
}

/// What a secret field stands at, for the person: the redesign shows a
/// kept password or key as saved rather than as an empty field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretState {
    /// Nothing typed or pasted, and nothing kept: Save needs one.
    Empty,
    /// Nothing typed or pasted, and the connection edited keeps one, which
    /// Save keeps.
    Saved,
    /// Typed or pasted: Save writes it (over a kept one).
    Edited,
}

impl SecretState {
    fn of(given: bool, kept: bool) -> Self {
        match (given, kept) {
            (true, _) => SecretState::Edited,
            (false, true) => SecretState::Saved,
            (false, false) => SecretState::Empty,
        }
    }
}

impl Secrets {
    /// The password field's state.
    pub fn password_state(&self) -> SecretState {
        SecretState::of(self.password, self.stored_password)
    }

    /// The pasted key's state (a managed key picked is the key row's, not
    /// this).
    pub fn key_state(&self) -> SecretState {
        SecretState::of(self.pem, self.stored_key)
    }
}

/// The port `text` names: `default` when it is empty, else a whole number
/// from 1 to 65535 in ASCII digits (spaces, tabs and line breaks round it
/// aside); `None` when it is not one. The SwiftUI form's rule is the same
/// (`ConnectionDraft.port`): "abc" used to save as 22 and "70000" as it
/// was (B294).
pub fn port(text: &str, default: u16) -> Option<u16> {
    let text = text.trim_matches([' ', '\t', '\n', '\r']);
    if text.is_empty() {
        return Some(default);
    }
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u32>()
        .ok()
        .filter(|n| (1..=65535).contains(n))
        .map(|n| n as u16)
}

/// The SSH port when its field is left empty.
pub const DEFAULT_PORT: u16 = 22;
/// The SOCKS5 proxy's port when its field is left empty.
pub const DEFAULT_PROXY_PORT: u16 = 1080;

/// The port field holds no port.
pub fn port_is_wrong(state: &FormState) -> bool {
    port(&state.port, DEFAULT_PORT).is_none()
}

/// The proxy's port field holds no port, while the proxy is on (off, the
/// field is not shown and saving writes SOCKS5's port).
pub fn proxy_port_is_wrong(state: &FormState) -> bool {
    state.socks && port(&state.socks_port, DEFAULT_PROXY_PORT).is_none()
}

/// How mosh's UDP reaches a host behind a jump host: the saved
/// `jumpMoshRoute` (crates/session's `JumpMoshRoute`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum JumpRoute {
    /// The whole connection over SSH.
    #[default]
    Ssh,
    /// UDP straight to the target host.
    Direct,
    /// UDP to the jump host, which forwards it to the target.
    ViaJump,
}

impl JumpRoute {
    pub const ALL: [JumpRoute; 3] = [JumpRoute::Ssh, JumpRoute::Direct, JumpRoute::ViaJump];

    /// Its id, as the form and its host say it (and the store saves it).
    pub fn id(self) -> &'static str {
        match self {
            JumpRoute::Ssh => "ssh",
            JumpRoute::Direct => "direct",
            JumpRoute::ViaJump => "viaJump",
        }
    }

    pub fn named(id: &str) -> Option<JumpRoute> {
        JumpRoute::ALL.into_iter().find(|r| r.id() == id)
    }

    pub fn title(self) -> String {
        match self {
            JumpRoute::Ssh => t!("Over SSH"),
            JumpRoute::Direct => t!("UDP straight to the host"),
            JumpRoute::ViaJump => t!("UDP forwarded by the jump host"),
        }
    }
}

/// The nftables rules that make a jump host forward mosh's UDP ports to
/// `target`: what the form offers to copy for [`JumpRoute::ViaJump`].
/// `ports` is Settings' range; unset, mosh's own 60000–61000.
pub fn forward_rule(target: &str, ports: [i64; 2]) -> String {
    let [low, high] = if ports[0] > 0 && ports[1] >= ports[0] {
        ports
    } else {
        [60000, 61000]
    };
    let target = match target.trim() {
        "" => "TARGET_IP",
        t => t,
    };
    format!(
        "nft add table ip moshpit\n\
         nft add chain ip moshpit pre '{{ type nat hook prerouting priority -100; }}'\n\
         nft add chain ip moshpit post '{{ type nat hook postrouting priority 100; }}'\n\
         nft add rule ip moshpit pre udp dport {low}-{high} dnat to {target}\n\
         nft add rule ip moshpit post ip daddr {target} udp dport {low}-{high} masquerade"
    )
}

/// A connection's predictive echo (B531): as Settings says, or its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionPredict {
    /// As Settings › Connections › Predictive echo says.
    #[default]
    Settings,
    Adaptive,
    Always,
    Never,
    Experimental,
}

impl ConnectionPredict {
    /// All five, in the menu's order.
    pub const ALL: [ConnectionPredict; 5] = [
        ConnectionPredict::Settings,
        ConnectionPredict::Adaptive,
        ConnectionPredict::Always,
        ConnectionPredict::Never,
        ConnectionPredict::Experimental,
    ];

    /// Its id, as the form and its host say it.
    pub fn id(self) -> &'static str {
        match self {
            ConnectionPredict::Settings => "settings",
            ConnectionPredict::Adaptive => PredictMode::Adaptive.id(),
            ConnectionPredict::Always => PredictMode::Always.id(),
            ConnectionPredict::Never => PredictMode::Never.id(),
            ConnectionPredict::Experimental => PredictMode::Experimental.id(),
        }
    }

    /// The one with id `id`.
    pub fn named(id: &str) -> Option<ConnectionPredict> {
        ConnectionPredict::ALL.into_iter().find(|p| p.id() == id)
    }

    /// The connection's own mode; none: as Settings says.
    pub fn mode(self) -> Option<PredictMode> {
        match self {
            ConnectionPredict::Settings => None,
            ConnectionPredict::Adaptive => Some(PredictMode::Adaptive),
            ConnectionPredict::Always => Some(PredictMode::Always),
            ConnectionPredict::Never => Some(PredictMode::Never),
            ConnectionPredict::Experimental => Some(PredictMode::Experimental),
        }
    }

    /// For the connection's own `mode`; none: as Settings says.
    pub fn of(mode: Option<PredictMode>) -> ConnectionPredict {
        match mode {
            None => ConnectionPredict::Settings,
            Some(PredictMode::Adaptive) => ConnectionPredict::Adaptive,
            Some(PredictMode::Always) => ConnectionPredict::Always,
            Some(PredictMode::Never) => ConnectionPredict::Never,
            Some(PredictMode::Experimental) => ConnectionPredict::Experimental,
        }
    }

    /// What the menu calls it.
    pub fn title(self) -> String {
        match self.mode() {
            None => t!("As in Settings"),
            Some(mode) => mode.title(),
        }
    }
}

/// What is wrong with the host field, when something is (B517).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostProblem {
    /// Nothing, or spaces.
    Empty,
    /// More than a host: ssh's own syntax pasted whole (`dev@box`,
    /// `ssh://box`, `box:2222`, `[2001:db8::1]`) or spaces inside. Saved,
    /// it never resolved; the user and the port have their own fields.
    NotJustAHost,
}

impl HostProblem {
    /// What the field says under it.
    fn words(self) -> String {
        match self {
            HostProblem::Empty => required_words(),
            HostProblem::NotJustAHost => {
                t!("Just the host — the user and port have their own fields.")
            }
        }
    }
}

/// Structured fields extracted from a pasted SSH target or command such as
/// `user@host:2222`, `ssh://user@host:2222`, `ssh -p 2222 user@host`,
/// `[2001:db8::1]:2222`, or `host:2222`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTarget {
    pub host: String,
    pub user: Option<String>,
    pub port: Option<String>,
}

/// Parses a compound SSH target or command pasted into the Host field.
/// Returns `None` for an ordinary bare host (`example.com`, `2001:db8::1`) or
/// incomplete/unrecognized input so normal typing is never disrupted.
pub fn parse_ssh_target(raw: &str) -> Option<ParsedTarget> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut user: Option<String> = None;
    let mut port_val: Option<String> = None;
    let mut target: Option<&str> = None;
    let mut compound = false;

    // `ssh ...` command syntax: `ssh -p 2222 user@host` / `ssh user@host -p 2222`
    let mut tokens = trimmed.split_whitespace();
    if let Some(first) = tokens.next()
        && first.eq_ignore_ascii_case("ssh")
    {
        compound = true;
        let rest: Vec<&str> = tokens.collect();
        let mut i = 0;
        while i < rest.len() {
            let tok = rest[i];
            if tok == "-p" {
                let p = rest.get(i + 1)?;
                port(p, 22)?;
                port_val = Some((*p).to_owned());
                i += 2;
            } else if let Some(p) = tok.strip_prefix("-p").filter(|s| !s.is_empty()) {
                port(p, 22)?;
                port_val = Some(p.to_owned());
                i += 1;
            } else if tok == "-l" {
                let u = rest.get(i + 1)?;
                if u.is_empty() {
                    return None;
                }
                user = Some((*u).to_owned());
                i += 2;
            } else if let Some(u) = tok.strip_prefix("-l").filter(|s| !s.is_empty()) {
                user = Some(u.to_owned());
                i += 1;
            } else if matches!(
                tok,
                "-i" | "-F" | "-J" | "-o" | "-L" | "-R" | "-D" | "-W" | "-b" | "-c" | "-E" | "-m"
            ) {
                i += 2;
            } else if tok.starts_with('-') {
                i += 1;
            } else if target.is_none() {
                target = Some(tok);
                i += 1;
            } else {
                // Extra positional arguments (remote command): stop scanning.
                break;
            }
        }
    } else if trimmed.chars().any(char::is_whitespace) {
        return None;
    } else {
        target = Some(trimmed);
    }

    let mut spec = target?;
    if let Some(after_scheme) = spec
        .strip_prefix("ssh://")
        .or_else(|| spec.strip_prefix("SSH://"))
    {
        compound = true;
        spec = after_scheme.split('/').next().unwrap_or(after_scheme);
    }
    if spec.is_empty() {
        return None;
    }

    if let Some((u, h)) = spec.rsplit_once('@') {
        if u.is_empty() || h.is_empty() || u.chars().any(char::is_whitespace) {
            return None;
        }
        compound = true;
        user = Some(u.to_owned());
        spec = h;
    }

    let host = if let Some(rest) = spec.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        if inside.is_empty() {
            return None;
        }
        compound = true;
        if let Some(p) = after.strip_prefix(':') {
            if p.is_empty() {
                return None;
            }
            port(p, 22)?;
            port_val = Some(p.to_owned());
        } else if !after.is_empty() {
            return None;
        }
        inside
    } else if spec.matches(':').count() == 1 {
        let (h, p) = spec.split_once(':')?;
        if h.is_empty() || p.is_empty() {
            return None;
        }
        port(p, 22)?;
        compound = true;
        port_val = Some(p.to_owned());
        h
    } else {
        spec
    };

    if !compound || host_problem(host).is_some() {
        return None;
    }
    Some(ParsedTarget {
        host: host.to_owned(),
        user,
        port: port_val,
    })
}

/// What is wrong with `host` as typed, if anything: a name or an address
/// (IPv6 written bare, `2001:db8::1`), spaces round it ignored.
pub fn host_problem(host: &str) -> Option<HostProblem> {
    let host = host.trim();
    if host.is_empty() {
        return Some(HostProblem::Empty);
    }
    let pasted = host
        .chars()
        .any(|c| c.is_whitespace() || matches!(c, '@' | '/' | '[' | ']'))
        // One colon is a port after the host; two or more, an IPv6 address.
        || host.matches(':').count() == 1;
    pasted.then_some(HostProblem::NotJustAHost)
}

/// The host field holds no host, or more than one ([`host_problem`]).
pub fn host_is_wrong(state: &FormState) -> bool {
    host_problem(&state.host).is_some()
}

/// No user to sign in as (B517): it used to save, and every sign-in failed.
pub fn user_is_wrong(state: &FormState) -> bool {
    state.username.trim().is_empty()
}

/// The proxy is on and its host is empty, or spaces (B511): saved, every
/// connect went direct, past the proxy the person turned on. Or it holds
/// more than a host (B606): a proxy app's `127.0.0.1:1080` or
/// `socks5://127.0.0.1:1080` pasted whole, as the host field refuses
/// (B517), never resolved, and every connect failed at the proxy.
pub fn proxy_host_problem(state: &FormState) -> Option<HostProblem> {
    if !state.socks {
        return None;
    }
    host_problem(&state.socks_host)
}

/// The proxy is on and its host holds no host, or more than one
/// ([`proxy_host_problem`]).
pub fn proxy_host_is_wrong(state: &FormState) -> bool {
    proxy_host_problem(state).is_some()
}

/// Why the host's Save failed (`{"op": "failed", …}`, §6.5): the form
/// shows it in a banner under the bar, its contents kept, until the person
/// edits, saves again or closes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveFailure {
    /// The secret the keychain did not keep (the password, the key); none:
    /// the save itself was refused or failed, for `reason`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<Auth>,
    /// The host's words for what went wrong: what the banner says when no
    /// secret failed.
    pub reason: String,
    /// Saving again may work (the keychain was locked or busy): the banner
    /// offers Try again.
    pub retry: bool,
}

impl SaveFailure {
    /// What the banner says.
    pub fn words(&self) -> String {
        match self.secret {
            Some(Auth::Password) => t!("Couldn't save the password."),
            Some(Auth::Key) => t!("Couldn't save the key."),
            None => self.reason.clone(),
        }
    }
}

/// A message from the host.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// `{"op": "form", …}`: the draft to show.
    Form(Box<FormState>),
    /// `{"op": "failed", …}`: Save failed, and why.
    Failed(SaveFailure),
}

impl Message {
    /// The message of `json`, or why it is not one.
    pub fn parse(json: &str) -> Result<Message, String> {
        let (op, fields) = channel::split_op("connection-form", json)?;
        match op.as_str() {
            "form" => serde_json::from_value(serde_json::Value::Object(fields))
                .map(|state| Message::Form(Box::new(state)))
                .map_err(|e| format!("connection-form: form: {e}")),
            "failed" => serde_json::from_value(serde_json::Value::Object(fields))
                .map(Message::Failed)
                .map_err(|e| format!("connection-form: failed: {e}")),
            other => Err(format!("connection-form: no op {other:?}")),
        }
    }

    /// The JSON a host posts for it.
    pub fn to_json(&self) -> String {
        match self {
            Message::Form(state) => {
                let mut value = serde_json::to_value(state).expect("a state serializes");
                value["op"] = json!("form");
                value.to_string()
            }
            Message::Failed(failure) => {
                let mut value = serde_json::to_value(failure).expect("a failure serializes");
                value["op"] = json!("failed");
                value.to_string()
            }
        }
    }
}

/// An edit the user made (`{"ev": "set", "key": …, "value": …}`): the key
/// is [`FormState`]'s field. The password and the private key are not
/// among them: they stay in the host's fields.
#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    Name(String),
    Host(String),
    Port(String),
    Username(String),
    Auth(Auth),
    Mosh(bool),
    PredictMode(ConnectionPredict),
    MoshServerPath(String),
    Socks(bool),
    SocksHost(String),
    SocksPort(String),
    Mux(Mux),
    TmuxPath(String),
    HerdrPath(String),
    Emoji(String),
    /// The connection to go through (its id; empty: none).
    Via(String),
    /// How mosh's UDP goes through it.
    JumpRoute(JumpRoute),
    /// Made only to be gone through.
    JumpOnly(bool),
}

impl Field {
    /// The event that tells the host.
    pub fn event(&self) -> serde_json::Value {
        let (key, value) = match self {
            Field::Name(v) => ("name", json!(v)),
            Field::Host(v) => ("host", json!(v)),
            Field::Port(v) => ("port", json!(v)),
            Field::Username(v) => ("username", json!(v)),
            Field::Auth(v) => ("auth", json!(v)),
            Field::Mosh(v) => ("mosh", json!(v)),
            Field::PredictMode(v) => ("predictMode", json!(v.id())),
            Field::MoshServerPath(v) => ("moshServerPath", json!(v)),
            Field::Socks(v) => ("socks", json!(v)),
            Field::SocksHost(v) => ("socksHost", json!(v)),
            Field::SocksPort(v) => ("socksPort", json!(v)),
            Field::Mux(v) => ("mux", json!(v.id())),
            Field::TmuxPath(v) => ("tmuxPath", json!(v)),
            Field::HerdrPath(v) => ("herdrPath", json!(v)),
            Field::Emoji(v) => ("emoji", json!(v)),
            Field::Via(v) => ("via", json!(v)),
            Field::JumpRoute(v) => ("jumpRoute", json!(v.id())),
            Field::JumpOnly(v) => ("jumpOnly", json!(v)),
        };
        json!({"ev": "set", "key": key, "value": value})
    }

    /// The draft with this edit made.
    fn apply(&self, s: &mut FormState) {
        match self.clone() {
            Field::Name(v) => s.name = v,
            Field::Host(v) => s.host = v,
            Field::Port(v) => s.port = v,
            Field::Username(v) => s.username = v,
            Field::Auth(v) => s.auth = v,
            Field::Mosh(v) => s.mosh = v,
            Field::PredictMode(v) => s.predict_mode = v,
            Field::MoshServerPath(v) => s.mosh_server_path = v,
            Field::Socks(v) => s.socks = v,
            Field::SocksHost(v) => s.socks_host = v,
            Field::SocksPort(v) => s.socks_port = v,
            Field::Mux(v) => s.mux = v,
            Field::TmuxPath(v) => s.tmux_path = v,
            Field::HerdrPath(v) => s.herdr_path = v,
            Field::Emoji(v) => s.emoji = v,
            Field::Via(v) => go_through(s, v),
            Field::JumpRoute(v) => s.jump_route = v,
            Field::JumpOnly(v) => s.jump_only = v,
        }
    }
}

/// `s` going through the connection `via` (empty: none). Through one, the
/// SOCKS proxy is off (the jump host's own applies to its leg); mosh stays
/// as it was, and its route ([`JumpRoute`], SSH unless picked) says how
/// its UDP goes.
pub fn go_through(s: &mut FormState, via: String) {
    if !via.is_empty() {
        s.socks = false;
    }
    s.via = via;
}

/// Whether the draft can be saved: it has a name and a host (more than
/// white space), its ports are ports, and it has something to sign in with
/// ([`has_credential`]).
pub fn can_save(state: &FormState) -> bool {
    !state.name.trim().is_empty()
        && !host_is_wrong(state)
        && !user_is_wrong(state)
        && !port_is_wrong(state)
        && !proxy_port_is_wrong(state)
        && !proxy_host_is_wrong(state)
        && !emoji_is_wrong(state)
        && has_credential(state)
}

/// Whether the form UI allows submitting: Name is optional and defaults to
/// the trimmed host on save, so a new connection needs only Host, User and
/// a credential (or password-less auth).
pub fn can_submit(state: &FormState) -> bool {
    !host_is_wrong(state)
        && !user_is_wrong(state)
        && !port_is_wrong(state)
        && !proxy_port_is_wrong(state)
        && !proxy_host_is_wrong(state)
        && !emoji_is_wrong(state)
        && has_credential(state)
}

/// Whether any low-frequency / advanced option is already populated or active
/// on `state`, so the collapsible "More options" drawer opens automatically
/// when editing or creating a jump host.
pub fn has_advanced_options(state: &FormState) -> bool {
    !state.via.is_empty()
        || !state.via_users.is_empty()
        || state.jump_only
        || state.nested
        || state.mosh
        || state.socks
        || !state.socks_host.trim().is_empty()
        || !state.emoji.is_empty()
        || !state.mosh_server_path.is_empty()
        || !state.tmux_path.is_empty()
        || !state.herdr_path.is_empty()
}

/// The emoji field holds something that isn't one emoji ([`emoji`]).
pub fn emoji_is_wrong(state: &FormState) -> bool {
    emoji(&state.emoji).is_err()
}

/// The emoji field's text isn't one emoji.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotOneEmoji;

/// What a host's emoji field saves: none for an empty field (the mark
/// shows the key's face); else `text` without the spaces round it, which
/// must be exactly one grapheme cluster and an emoji (spaces alone are not). An emoji is
/// one shown as one by default (`Emoji_Presentation`: 🍓, 🐳, 👩‍💻, a flag),
/// or a character asked to show as one (followed by U+FE0F, ❤️) or a
/// keycap (1️⃣). Letters, digits and text symbols alone are not.
pub fn emoji(text: &str) -> Result<Option<String>, NotOneEmoji> {
    use unicode_properties::{EmojiStatus, UnicodeEmoji};
    use unicode_segmentation::UnicodeSegmentation;
    if text.is_empty() {
        return Ok(None);
    }
    let text = text.trim();
    let mut clusters = text.graphemes(true);
    let (Some(one), None) = (clusters.next(), clusters.next()) else {
        return Err(NotOneEmoji);
    };
    let shown_as_emoji = one.chars().any(|c| {
        matches!(
            c.emoji_status(),
            EmojiStatus::EmojiPresentation
                | EmojiStatus::EmojiPresentationAndModifierBase
                | EmojiStatus::EmojiPresentationAndEmojiComponent
                | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
        )
    });
    let asked = one.chars().any(|c| c == '\u{FE0F}' || c == '\u{20E3}')
        && one.chars().next().is_some_and(|c| c.is_emoji_char());
    if shown_as_emoji || asked {
        Ok(Some(one.to_owned()))
    } else {
        Err(NotOneEmoji)
    }
}

/// Saving leaves the connection something to sign in with. A key: one
/// picked (the host names it only while it is in SSH Keys), one pasted,
/// or the one the connection edited keeps. A key connection with none used
/// to save and could never sign in (B294). A password connection may have
/// none: a host that lets the account in on who it is (Tailscale SSH) asks
/// for nothing, and one that does want a password has it asked when it
/// connects. Not one whose saved password this device lacks (B782): that
/// waits for the password again.
pub fn has_credential(state: &FormState) -> bool {
    match state.auth {
        // Not one whose own item holds a key: switched to a password, it
        // needs the password that replaces the key (`NewSecretNeeded`).
        Auth::Password => {
            state.secrets.password
                || state.secrets.stored_password
                || (!state.secrets.stored_key
                    && state
                        .missing
                        .as_ref()
                        .is_none_or(|missing| missing.secret != Auth::Password))
        }
        Auth::Key => state.key.is_some() || state.secrets.pem || state.secrets.stored_key,
    }
}

/// The page's props: the surface whose channel it talks through.
#[derive(Clone, PartialEq, Props)]
pub struct ScreenProps {
    /// The surface's id ([`Channel::find`]).
    pub surface: Prop<u64>,
}

type Tell = Rc<dyn Fn(serde_json::Value)>;

/// The draft as the page has it, and what tells the host.
#[derive(Clone)]
struct Draft {
    state: Signal<Option<FormState>>,
    /// The fields left so far: their errors show.
    checked: Signal<Checked>,
    /// Why the last Save failed, while it stands (an edit, Save again or
    /// the banner's close ends it).
    failure: Signal<Option<SaveFailure>>,
    /// Bumped when a smart SSH target paste fills multiple CONNECTION fields
    /// so only the CONNECTION inputs remount with their split values.
    conn_revision: Signal<u64>,
    /// Whether the collapsible "More options" drawer is expanded.
    show_more: Signal<bool>,
    tell: Tell,
}

impl Draft {
    fn read<T: Default>(&self, f: impl Fn(&FormState) -> T) -> T {
        self.state.with(|s| s.as_ref().map(&f).unwrap_or_default())
    }

    /// Makes `field`'s edit and tells the host. A failed Save's banner goes:
    /// the draft is not the one that failed any more.
    fn set(&self, field: Field) {
        self.failure.set(None);
        (self.tell)(field.event());
        self.state.update(|s| {
            if let Some(s) = s {
                field.apply(s);
            }
        });
    }

    /// What sets a field from a value.
    fn setter<T: 'static>(&self, field: fn(T) -> Field) -> impl Fn(T) + 'static {
        let draft = self.clone();
        move |value| draft.set(field(value))
    }

    /// What hears the host's secret field `which` say whether it holds
    /// anything (its `filled` event): the page's own [`Secrets`] follow; the
    /// host knows already.
    fn secret_filled(&self, which: fn(&mut Secrets) -> &mut bool) -> impl Fn(bool) + 'static {
        let state = self.state;
        move |filled| {
            state.update(|s| {
                if let Some(s) = s {
                    *which(&mut s.secrets) = filled;
                }
            });
        }
    }
}

/// Which fields have been left (or came from the host wrong already): a
/// field says what is wrong with it only then, never while it is being
/// typed in (§6.5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Checked {
    name: bool,
    host: bool,
    user: bool,
    port: bool,
    proxy_port: bool,
    proxy_host: bool,
    emoji: bool,
}

/// The error under a field: `wrong` once the field has been left.
fn error_once(
    state: Signal<Option<FormState>>,
    checked: Signal<Checked>,
    left: fn(&Checked) -> bool,
    wrong: fn(&FormState) -> bool,
    words: fn() -> String,
) -> impl Fn() -> Option<SharedString> + 'static {
    move || {
        (checked.with(left) && state.with(|s| s.as_ref().is_some_and(wrong)))
            .then(|| SharedString::from(words()))
    }
}

/// What a port must be.
fn port_words() -> String {
    t!("Port must be between 1 and 65535.")
}

fn required_words() -> String {
    t!("Required")
}

/// What the emoji field must hold.
fn emoji_words() -> String {
    t!("One emoji, or leave it empty.")
}

/// Add connection / Edit connection.
#[component]
pub fn ConnectionFormScreen(props: ScreenProps) -> impl IntoElement {
    let channel = Channel::find(props.surface.get_untracked());
    let params = channel.as_ref().map(|c| c.params()).unwrap_or_default();
    let bar = BarMetrics::or_standard(params.bar);
    let state = signal(None::<FormState>);
    let checked = signal(Checked::default());
    let failure = signal(None::<SaveFailure>);
    let conn_revision = signal(0_u64);
    let show_more = signal(false);
    // Each post from the host makes the fields again from it (the host
    // only posts when the page is made or when what it owns changes).
    let generation = signal(0_u64);
    channel::hear(
        channel.as_ref(),
        Screen::ConnectionForm,
        Message::parse,
        move |message| match message {
            Message::Form(next) => {
                // A port the saved connection already has wrong (an old app
                // saved "70000" as it was) is not being typed: it says so
                // at once. So does a saved connection's missing user (B517)
                // and an emoji the form refuses (B551); a new connection's
                // empty fields stay quiet until left. Name is optional and
                // defaults to host on submit.
                let editing = next.editing;
                checked.update(|c| {
                    c.port |= port_is_wrong(&next);
                    c.proxy_port |= proxy_port_is_wrong(&next);
                    c.proxy_host |= proxy_host_is_wrong(&next);
                    c.host |= host_problem(&next.host) == Some(HostProblem::NotJustAHost);
                    c.user |= editing && user_is_wrong(&next);
                    c.emoji |= emoji_is_wrong(&next);
                });
                if has_advanced_options(&next) {
                    show_more.set(true);
                }
                state.set(Some(*next));
                generation.update(|g| *g += 1);
            }
            Message::Failed(why) => failure.set(Some(why)),
        },
    );
    let draft = Draft {
        state,
        checked,
        failure,
        conn_revision,
        show_more,
        tell: tell_host(channel),
    };
    let scrolled = nav_bar::ScrollEdge::new();
    let ready = computed(move || state.with(Option::is_some));
    let editing = computed(move || state.with(|s| s.as_ref().is_some_and(|s| s.editing)));
    let nested = computed(move || state.with(|s| s.as_ref().is_some_and(|s| s.nested)));
    let savable = computed(move || state.with(|s| s.as_ref().is_some_and(can_submit)));
    let submit = {
        let draft = draft.clone();
        move |ev: &'static str| {
            if !savable.get_untracked() {
                return;
            }
            // Name is optional: default to trimmed host right before saving so
            // the shared Rust draft validator receives a non-empty name.
            let default_name = draft.state.with_untracked(|s| {
                s.as_ref().and_then(|s| {
                    s.name
                        .trim()
                        .is_empty()
                        .then(|| s.host.trim().to_owned())
                        .filter(|h| !h.is_empty())
                })
            });
            if let Some(host_name) = default_name {
                draft.set(Field::Name(host_name));
            }
            draft.failure.set(None);
            (draft.tell)(json!({"ev": ev}));
        }
    };
    let save_and_connect = {
        let submit = submit.clone();
        Rc::new(move || submit("save-and-connect"))
    };
    let body = {
        let draft = draft.clone();
        let save_and_connect = save_and_connect.clone();
        move || {
            let _ = generation.get();
            let draft = draft.clone();
            let save_and_connect = save_and_connect.clone();
            untracked(move || {
                sections(bar, scrolled, draft, savable, save_and_connect).into_element()
            })
        }
    };
    let failure = draft.failure;
    let (cancel, save) = {
        let a = draft.tell.clone();
        let submit = submit.clone();
        (move || a(json!({"ev": "cancel"})), move || submit("save"))
    };
    // Made again when whether one stands, or whether it may be retried,
    // changes; its words follow the failure.
    let failed = {
        let save = save.clone();
        move || {
            let shown = failure.with(|f| f.as_ref().map(|f| f.retry));
            let save = save.clone();
            untracked(move || match shown {
                None => view().into_element(),
                Some(retry) => failed_banner(bar, failure, retry, save).into_element(),
            })
        }
    };
    view()
        .flex_1()
        .relative()
        .bg(move || token("background"))
        .test_id("connection-form")
        .child(crate::boundary::ready_body(
            move || ready.get(),
            move || dynamic(body.clone()),
            draft.tell.clone(),
        ))
        .child(dynamic(failed))
        .child(dynamic(move || {
            let title = if editing.get() {
                t!("Edit connection")
            } else {
                t!("Add connection")
            };
            let show_save = editing.get() || nested.get();
            let (cancel, save) = (cancel.clone(), save.clone());
            untracked(move || {
                let trailing = if show_save {
                    vec![nav_bar::BarButton {
                        label: t!("Save"),
                        content: nav_bar::BarContent::Confirm,
                        enabled: savable,
                        emphasized: true,
                        test_id: "save-connection",
                        on_press: Box::new(save),
                        menu: None,
                    }]
                } else {
                    vec![]
                };
                nav_bar::nav_bar(nav_bar::NavBar {
                    metrics: bar,
                    back_title: String::new(),
                    title: Box::new(move || title.clone()),
                    leading: Some(nav_bar::BarButton {
                        label: t!("Cancel"),
                        content: nav_bar::BarContent::Close,
                        enabled: computed(|| true),
                        emphasized: false,
                        test_id: "connection-form-cancel",
                        on_press: Box::new(cancel),
                        menu: None,
                    }),
                    trailing,
                    on_back: Box::new(|| {}),
                    scrolled,
                })
            })
        }))
}

/// Why Save failed, in R3's destructive banner just under the bar, over
/// the form (which keeps what it holds): Try again when saving again may
/// work, and a close button.
fn failed_banner(
    bar: BarMetrics,
    failure: Signal<Option<SaveFailure>>,
    retry: bool,
    save: impl Fn() + 'static,
) -> View {
    let words = move || {
        failure
            .with(|f| f.as_ref().map(SaveFailure::words).unwrap_or_default())
            .into()
    };
    let mut notice = banner(BannerTone::Destructive, words)
        .on_close(move || failure.set(None))
        .test_id("connection-form-failed");
    if retry {
        notice = notice
            .action(t!("Try again"), save)
            .action_test_id("connection-form-retry");
    }
    view()
        .absolute()
        .top(move || nav_bar::bar_space(bar))
        .left_0()
        .right_0()
        .px(move || px(nav_bar::margin()))
        .pt(px(8.0))
        .pointer_events(PointerEvents::BoxNone)
        .child(notice)
}

/// What tells the host `event`, if the page has a channel.
fn tell_host(channel: Option<Arc<Channel>>) -> Tell {
    Rc::new(move |event| {
        if let Some(channel) = &channel {
            channel.tell(&event);
        }
    })
}

/// The sections, on the redesign's page ([`page::page`]): under the bar,
/// `space-6` apart, scrolling under it.
fn sections(
    bar: BarMetrics,
    scrolled: nav_bar::ScrollEdge,
    draft: Draft,
    savable: Memo<bool>,
    save_and_connect: Rc<dyn Fn()>,
) -> Scroll {
    let editing = draft.read(|s| s.editing);
    let nested = draft.read(|s| s.nested);
    let mut sections = vec![
        connection(&draft),
        duplicate_banner(&draft),
        sign_in(&draft),
    ];
    if !editing && !nested {
        sections.push(save_and_connect_cta(savable, save_and_connect));
    }
    sections.push(more_options(&draft));
    if editing && !nested {
        sections.push(delete(&draft));
    }
    page::page(bar, scrolled, "connection-form-list", sections)
}

/// Primary CTA for new connections: save and jump straight into connecting.
fn save_and_connect_cta(savable: Memo<bool>, on_press: Rc<dyn Fn()>) -> AnyElement {
    view()
        .w_full()
        .child(
            button(t!("Save & Connect"))
                .variant(Variant::Primary)
                .size(Size::Lg)
                .disabled(move || !savable.get())
                .on_press(move || on_press())
                .test_id("save-and-connect"),
        )
        .into_element()
}

/// Collapsible drawer holding lower-frequency options (jump host, proxy,
/// mosh, multiplexer & appearance emoji) so first-time connection setup stays
/// concise while every option remains one tap away.
fn more_options(draft: &Draft) -> AnyElement {
    let show_more = draft.show_more;
    let toggle = section()
        .row(
            row(t!("More options"))
                .subtitle(t!("Jump host, proxy, mosh & advanced"))
                .wrap_subtitle()
                .disclosure(move || show_more.get())
                .on_press(move || show_more.update(|open| *open = !*open))
                .test_id("connection-form-more-toggle"),
        )
        .into_element();
    let expanded = {
        let draft = draft.clone();
        when(
            move || show_more.get(),
            move || {
                view()
                    .w_full()
                    .gap(px(page::BETWEEN))
                    .child(jump_host(&draft))
                    .child(jump_only(&draft))
                    .child(mosh(&draft))
                    .child(proxy(&draft))
                    .child(advanced(&draft))
            },
        )
    };
    view()
        .w_full()
        .gap(px(page::BETWEEN))
        .child(toggle)
        .child(expanded)
        .into_element()
}

/// A warning under CONNECTION when this would duplicate another saved
/// connection (B532), once its name or address has been left; Save still
/// saves.
fn duplicate_banner(draft: &Draft) -> AnyElement {
    let (state, checked) = (draft.state, draft.checked);
    let shown = move || {
        checked
            .with(|c| c.name || c.host || c.user)
            .then(|| state.with(|s| s.as_ref().and_then(duplicate)))
            .flatten()
    };
    banner(BannerTone::Warning, move || {
        shown().map(|d| d.words()).unwrap_or_default().into()
    })
    .shown(move || shown().is_some())
    .test_id("connection-form-duplicate")
    .into_element()
}

// --- CONNECTION ----------------------------------------------------------------------

/// What a field starts from: the draft's text when it is made (and made
/// again, crossing into or out of the accessibility sizes: B282).
fn start(draft: &Draft, f: fn(&FormState) -> String) -> impl Fn() -> String + 'static {
    let draft = draft.clone();
    move || draft.read(f)
}

/// Marks a field left, so its error (if any) shows.
fn leave(draft: &Draft, mark: fn(&mut Checked)) -> impl Fn() + 'static {
    let checked = draft.checked;
    move || checked.update(mark)
}

fn connection(draft: &Draft) -> AnyElement {
    let draft = draft.clone();
    let revision = draft.conn_revision;
    remount(move || revision.get(), move || connection_fields(&draft)).into_element()
}

fn connection_fields(draft: &Draft) -> AnyElement {
    let state = draft.state;
    let checked = draft.checked;
    let (host, port, user, name) = (element_ref(), element_ref(), element_ref(), element_ref());
    let apply_parsed = {
        let draft = draft.clone();
        Rc::new(move |parsed: ParsedTarget| {
            draft.set(Field::Host(parsed.host));
            if let Some(parsed_user) = parsed.user {
                draft.set(Field::Username(parsed_user));
            }
            if let Some(parsed_port) = parsed.port {
                draft.set(Field::Port(parsed_port));
            }
            draft.conn_revision.update(|r| *r += 1);
        })
    };
    let on_host_change = {
        let draft = draft.clone();
        let apply_parsed = apply_parsed.clone();
        move |value: String| {
            // Only auto-split live on paste/autofill (multi-character jump) so
            // character-by-character typing (e.g. `user@host:2222`) never splits
            // prematurely on the first digit of the port; typed compound targets
            // still split cleanly on blur / Return below.
            let prev_len = draft.read(|s| s.host.chars().count());
            let pasted = value.chars().count().saturating_sub(prev_len) > 1;
            if pasted && let Some(parsed) = parse_ssh_target(&value) {
                apply_parsed(parsed);
            } else {
                draft.set(Field::Host(value));
            }
        }
    };
    let on_host_blur = {
        let draft = draft.clone();
        move || {
            let current = draft.read(|s| s.host.clone());
            if let Some(parsed) = parse_ssh_target(&current) {
                apply_parsed(parsed);
            }
            draft.checked.update(|c| c.host = true);
        }
    };
    section()
        .header(t!("CONNECTION"))
        .item(
            field(
                t!("Host"),
                text_input()
                    .mono()
                    .keyboard(KeyboardType::Url)
                    .default_value(start(draft, |s| s.host.clone()))
                    .placeholder("user@example.com")
                    .element_ref(&host)
                    .next(&port)
                    .on_change(on_host_change)
                    .on_blur(on_host_blur),
            )
            .error(move || {
                checked
                    .with(|c| c.host)
                    .then(|| state.with(|s| s.as_ref().and_then(|s| host_problem(&s.host))))
                    .flatten()
                    .map(|problem| SharedString::from(problem.words()))
            })
            .test_id("connection-form-host"),
            Inset::Content,
        )
        .item(
            field(
                t!("Port"),
                number_input()
                    .leading()
                    .default_value(start(draft, |s| s.port.clone()))
                    .placeholder("22")
                    .element_ref(&port)
                    .next(&user)
                    .on_change(draft.setter(Field::Port))
                    .on_blur(leave(draft, |c| c.port = true)),
            )
            .error(error_once(
                state,
                checked,
                |c| c.port,
                port_is_wrong,
                port_words,
            ))
            .test_id("connection-form-port"),
            Inset::Content,
        )
        .item(
            field(
                t!("User"),
                text_input()
                    .mono()
                    .default_value(start(draft, |s| s.username.clone()))
                    .placeholder("root")
                    .element_ref(&user)
                    .next(&name)
                    .on_change(draft.setter(Field::Username))
                    .on_blur(leave(draft, |c| c.user = true)),
            )
            .error(error_once(
                state,
                checked,
                |c| c.user,
                user_is_wrong,
                required_words,
            ))
            .test_id("connection-form-username"),
            Inset::Content,
        )
        .item(
            field(
                t!("Name"),
                text_input()
                    .default_value(start(draft, |s| s.name.clone()))
                    .placeholder(t!("Optional (defaults to host)"))
                    .element_ref(&name)
                    .on_change(draft.setter(Field::Name))
                    .on_blur(leave(draft, |c| c.name = true)),
            )
            .test_id("connection-form-name"),
            Inset::Content,
        )
        .test_id("connection-form-connection")
        .into_element()
}

// --- SIGN IN ----------------------------------------------------------------------------

fn sign_in(draft: &Draft) -> AnyElement {
    let state = draft.state;
    let auth = computed(move || state.with(|s| s.as_ref().map(|s| s.auth).unwrap_or_default()));
    let pick = draft.setter(Field::Auth);
    let header = view()
        .ps(px(PADDING_X))
        .child(eyebrow(text(t!("SIGN IN"))).role(AccessibilityRole::Header));
    let segments = view()
        .w_full()
        .min_h(px(touch_target()))
        .justify_center()
        .child(
            segmented(
                [t!("Password"), t!("SSH key")],
                move || Some(if auth.get() == Auth::Password { 0 } else { 1 }),
                move |index| {
                    pick(if index == 0 {
                        Auth::Password
                    } else {
                        Auth::Key
                    })
                },
            )
            .label(t!("Sign in with"))
            .test_id("connection-form-auth"),
        );
    // Made again only when the method changes, from the draft as it is
    // then: a region that read the draft as it went would be made again on
    // every edit, and edits already queued for the old field would be lost.
    let below = {
        let draft = draft.clone();
        move || {
            let draft = draft.clone();
            untracked(move || match auth.get_untracked() {
                Auth::Password => password(&draft),
                Auth::Key => key_rows(draft),
            })
        }
    };
    let method = move || match auth.get() {
        Auth::Password => 0,
        Auth::Key => 1,
    };
    view()
        .w_full()
        .gap(px(8.0))
        .test_id("connection-form-sign-in")
        .child(header)
        .child(segments)
        .child(section().item(remount(method, below), Inset::Content))
        .into_element()
}

/// The password, in the host's secure field (`moshpit/connection-password`:
/// what is typed stays there): "Saved" while the connection keeps one and
/// nothing is typed, "Replaces saved" once something is.
fn password(draft: &Draft) -> AnyElement {
    let state = draft.state;
    let secrets = move || state.with(|s| s.as_ref().map(|s| s.secrets).unwrap_or_default());
    let filled = draft.secret_filled(|s| &mut s.password);
    let mut field = secret_field(
        t!("Password"),
        "moshpit/connection-password",
        "connection-form-password",
    )
    .placeholder(t!("Enter password or passphrase"))
    .shown(move || {
        let s = secrets();
        SecretShown::of(s.password, s.stored_password)
    })
    .on_filled(filled)
    .test_id("connection-form-password-field");
    // Not on this iPhone (B782): it says whose, and takes the keyboard.
    if let Some(missing) = missing(draft, Auth::Password) {
        field = field.description(missing.words()).auto_focus();
    }
    field.into_element()
}

/// The secret of `kind` the connection edited names and this device
/// doesn't hold, if that is what is missing (B782).
fn missing(draft: &Draft, kind: Auth) -> Option<Missing> {
    draft.read(|s| s.missing.clone().filter(|m| m.secret == kind))
}

/// The key row (always: the way into the key picker's generate and import)
/// and, with no managed key picked, the PEM editor under it.
fn key_rows(draft: Draft) -> AnyElement {
    let state = draft.state;
    let picked = computed(move || state.with(|s| s.as_ref().and_then(|s| s.key.clone())));
    let tell = draft.tell.clone();
    let key_row = row(t!("SSH key"))
        .value_with(move || {
            picked
                .get()
                .map_or_else(|| t!("Paste PEM"), |key| key.label)
                .into()
        })
        .chevron()
        .on_press(move || tell(json!({"ev": "pick-key"})))
        .test_id("key-picker-row");
    let pem = {
        let draft = draft.clone();
        move || {
            view()
                .w_full()
                .child(separator(16.0))
                .child(pem_editor(&draft))
        }
    };
    view()
        .w_full()
        .child(key_row)
        .child(when(move || picked.with(Option::is_none), pem))
        .into_element()
}

/// "Private Key (PEM)" over the host's mono editor
/// (`moshpit/connection-pem`: what is pasted stays there, and it grows
/// with the key) on the terminal's ground. Props `identifier`, `label`,
/// `fontSize`, `textColor`, `tint`.
fn pem_editor(draft: &Draft) -> AnyElement {
    let filled = Rc::new(draft.secret_filled(|s| &mut s.pem));
    // Not on this iPhone (B782): it says whose under the editor, which
    // takes the keyboard.
    let missing = missing(draft, Auth::Key);
    let mut editor = native("moshpit/connection-pem")
        .w_full()
        .min_h(px(84.0))
        .prop("identifier", json!("private-key-editor"))
        .prop("label", json!(t!("Private Key (PEM)")))
        .prop("fontSize", move || json!(face::scaled(11.0, font_scale())))
        .prop("textColor", move || hex("foreground"))
        .prop("tint", move || hex("primary"))
        .on_native_event(move |event: &NativeEvent| {
            if &*event.name == "filled"
                && let Some(full) = event.data.as_bool()
            {
                filled(full);
            }
        });
    if let Some(missing) = &missing {
        editor = editor
            .accessibility_description(missing.words())
            .prop("autoFocus", json!(true));
    }
    let note = missing.map(|missing| {
        TextToken::Footnote
            .apply(text(missing.words()))
            .text_color(move || token("muted-foreground"))
            .accessibility_elements_hidden(true)
            .test_id("connection-form-pem-missing")
    });
    view()
        .w_full()
        .px(px(16.0))
        .py(px(12.0))
        .gap(px(6.0))
        .child(
            TextToken::Subhead
                .apply(text(t!("Private Key (PEM)")))
                .text_color(move || token("muted-foreground")),
        )
        .child(
            view()
                .w_full()
                .min_h(px(84.0 + 16.0))
                .p(px(8.0))
                .bg(move || token("terminal-bg"))
                .rounded(px(number("radius-sm")))
                .border_curve(BorderCurve::Continuous)
                .border(px(1.0))
                .border_color(move || token("border"))
                .child(editor),
        )
        .children(note)
        .into_element()
}

/// `name` as the host's props take a color: `#RRGGBB(AA)`.
fn hex(name: &'static str) -> serde_json::Value {
    json!(hex_string(Rgba::from(color(token(name)))))
}

// --- MOSH -------------------------------------------------------------------------------

/// A switch row, and under it while it is on, `more` (each with its
/// separator): one item, so a section draws no separator for rows that
/// are not there.
fn expanding(
    switch_row: Row,
    on: Memo<bool>,
    more: impl Fn() -> Vec<AnyElement> + 'static,
) -> AnyElement {
    let more = Rc::new(more);
    view()
        .w_full()
        .child(switch_row)
        .child(when(
            move || on.get(),
            move || {
                view().w_full().children(
                    more()
                        .into_iter()
                        .flat_map(|row| [separator(Inset::Content.points()).into_element(), row]),
                )
            },
        ))
        .into_element()
}

// --- JUMP HOST ---------------------------------------------------------------------

/// The connection to go through (F1): straight to the host, or another
/// saved connection reached directly, or a new one made on the spot. Not
/// in the form that makes one (one hop); with connections that go through
/// this one it is off and names them: a jump host goes straight to its own
/// host.
fn jump_host(draft: &Draft) -> AnyElement {
    let state = draft.state;
    let shown = computed(move || state.with(|s| s.as_ref().is_some_and(|s| !s.nested)));
    let draft = draft.clone();
    view()
        .w_full()
        .child(when(
            move || shown.get(),
            move || {
                // The choices change under the form (a jump host just made):
                // the section is made again from them.
                let state = draft.state;
                let key = move || {
                    state.with(|s| {
                        use std::hash::{Hash, Hasher};
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        if let Some(s) = s {
                            (&s.via, &s.via_users).hash(&mut h);
                            for c in &s.via_choices {
                                (&c.id, &c.name, &c.detail).hash(&mut h);
                            }
                        }
                        h.finish()
                    })
                };
                let draft = draft.clone();
                remount(key, move || jump_host_section(&draft))
            },
        ))
        .into_element()
}

fn jump_host_section(draft: &Draft) -> AnyElement {
    let state = draft.state;
    let users = draft.read(|s| s.via_users.clone());
    let section = section()
        .header(t!("JUMP HOST"))
        .test_id("connection-form-jump-host");
    if !users.is_empty() {
        let names = users
            .iter()
            .cloned()
            .reduce(|list, name| t!("%@, %@", arg1 = list, arg2 = name))
            .unwrap_or_default();
        return section
            .row(
                row(t!("Connect via"))
                    .value(t!("Direct"))
                    .subtitle(t!(
                        "This connection is the jump host for %@, so it connects directly.",
                        arg1 = names
                    ))
                    .wrap_subtitle()
                    .disabled(|| true)
                    .test_id("connection-form-via"),
            )
            .into_element();
    }
    let (choices, via) = draft.read(|s| (s.via_choices.clone(), s.via.clone()));
    let mut options = vec![option("", t!("Direct"))];
    options.extend(
        choices
            .iter()
            .map(|c| option(c.id.clone(), c.name.clone()).detail(c.detail.clone())),
    );
    // Saved through one no longer there (deleted, or not one hop any
    // more): said as such until another is picked; never a direct dial.
    if !via.is_empty() && !choices.iter().any(|c| c.id == via) {
        options.push(option(via.clone(), t!("Deleted connection")));
    }
    options.push(option(NEW_VIA, t!("New connection…")));
    let pick = draft.setter(Field::Via);
    let tell = draft.tell.clone();
    let edit = choices.iter().find(|c| c.id == via).map(|c| {
        let (id, tell) = (c.id.clone(), draft.tell.clone());
        row(t!("Edit jump host…"))
            .on_press(move || tell(json!({"ev": "edit-jump", "id": id})))
            .test_id("connection-form-edit-jump")
    });
    let section = section.item(
        select(
            t!("Connect via"),
            options,
            move || state.with(|s| s.as_ref().map(|s| s.via.clone()).unwrap_or_default().into()),
            move |id| {
                if id.as_ref() == NEW_VIA {
                    tell(json!({"ev": "new-jump"}));
                } else {
                    pick(id.to_string());
                }
            },
        )
        .test_id("connection-form-via"),
        Inset::Content,
    );
    let section = match edit {
        Some(edit) => section.row(edit),
        None => section,
    };
    section
        .footer(t!(
            "Signs in to it first with its own key or password, then reaches this host from there."
        ))
        .into_element()
}

/// "Jump host only": off Home, in the "Connect via" pickers. Not for a
/// connection that goes through another (it can't be gone through).
fn jump_only(draft: &Draft) -> AnyElement {
    let state = draft.state;
    let on = computed(move || state.with(|s| s.as_ref().is_some_and(|s| s.jump_only)));
    let shown = computed(move || state.with(|s| s.as_ref().is_some_and(|s| !goes_through(s))));
    let set = Rc::new(draft.setter(Field::JumpOnly));
    view()
        .w_full()
        .child(when(
            move || shown.get(),
            move || {
                let set = set.clone();
                section()
                    .row(
                        row(t!("Jump host only")).trailing(
                            switch(move || on.get(), move |v| set(v))
                                .label(t!("Jump host only"))
                                .test_id("toggle-jump-only"),
                        ),
                    )
                    .footer(t!("Not listed on Home; pick it under Connect via."))
                    .test_id("connection-form-jump-only")
                    .into_element()
            },
        ))
        .into_element()
}

fn mosh(draft: &Draft) -> AnyElement {
    let state = draft.state;
    let on = computed(move || state.with(|s| s.as_ref().is_some_and(|s| s.mosh)));
    let set = draft.setter(Field::Mosh);
    let toggle = row(t!("Use mosh"))
        .subtitle(t!("Survives network changes; needs UDP."))
        .wrap_subtitle()
        .trailing(
            switch(move || on.get(), set)
                .label(t!("Use mosh"))
                .test_id("toggle-use-mosh"),
        );
    let rows = {
        let draft = draft.clone();
        move || mosh_rows(&draft)
    };
    section()
        .header(t!("MOSH"))
        .item(expanding(toggle, on, rows), Inset::Content)
        .footer(t!("UDP ports are set in Settings, for every connection."))
        .test_id("connection-form-mosh")
        .into_element()
}

/// The mosh rows that only exist when mosh does.
fn mosh_rows(draft: &Draft) -> Vec<AnyElement> {
    let state = draft.state;
    let mode =
        computed(move || state.with(|s| s.as_ref().map(|s| s.predict_mode).unwrap_or_default()));
    let pick = draft.setter(Field::PredictMode);
    vec![
        select(
            t!("Predict Mode"),
            ConnectionPredict::ALL.map(|p| option(p.id(), p.title())),
            move || mode.get().id().into(),
            move |id| {
                if let Some(predict) = ConnectionPredict::named(&id) {
                    pick(predict);
                }
            },
        )
        .test_id("connection-form-predict")
        .into_element(),
        field(
            t!("mosh-server path"),
            text_input()
                .mono()
                .default_value(start(draft, |s| s.mosh_server_path.clone()))
                .placeholder(t!("Automatic"))
                .on_change(draft.setter(Field::MoshServerPath)),
        )
        .layout(FieldLayout::Stacked)
        .test_id("connection-form-mosh-server")
        .into_element(),
        jump_route(draft),
    ]
}

/// "When going through a jump host": only with a jump host picked (mosh is
/// on, or these rows wouldn't be here). Forwarded: the rules to copy, and
/// what else the hosts need.
fn jump_route(draft: &Draft) -> AnyElement {
    let state = draft.state;
    let through = computed(move || state.with(|s| s.as_ref().is_some_and(goes_through)));
    let draft = draft.clone();
    view()
        .w_full()
        .child(when(move || through.get(), move || {
            let route = computed(move || {
                state.with(|s| s.as_ref().map(|s| s.jump_route).unwrap_or_default())
            });
            let pick = draft.setter(Field::JumpRoute);
            let picker = select(
                t!("When going through a jump host"),
                JumpRoute::ALL.map(|r| option(r.id(), r.title())),
                move || route.get().id().into(),
                move |id| {
                    if let Some(r) = JumpRoute::named(&id) {
                        pick(r);
                    }
                },
            )
            .test_id("connection-form-jump-route")
            .into_element();
            let forwarded = computed(move || route.get() == JumpRoute::ViaJump);
            let rule = move || {
                state.with(|s| {
                    s.as_ref()
                        .map(|s| forward_rule(&s.host, s.udp_ports))
                        .unwrap_or_default()
                })
            };
            view()
                .w_full()
                .child(picker)
                .child(when(move || forwarded.get(), move || {
                    view()
                        .w_full()
                        .child(
                            row(t!("Forwarding rule for the jump host"))
                                .subtitle_with(move || rule().into())
                                .wrap_subtitle()
                                .mono_subtitle()
                                .value(t!("Copy"))
                                .on_press(move || set_clipboard(rule()))
                                .test_id("connection-form-forward-rule"),
                        )
                        .child(
                            row(t!("Also needed"))
                                .subtitle(t!(
                                    "Allow these UDP ports in the security groups of both hosts, and turn on net.ipv4.ip_forward on the jump host."
                                ))
                                .wrap_subtitle()
                                .test_id("connection-form-forward-note"),
                        )
                        .into_element()
                }))
                .into_element()
        }))
        .into_element()
}

// --- PROXY ------------------------------------------------------------------------------

fn proxy(draft: &Draft) -> AnyElement {
    let state = draft.state;
    let through = computed(move || state.with(|s| s.as_ref().is_some_and(goes_through)));
    let draft = draft.clone();
    // Through a jump host, its own proxy (if any) carries its leg.
    view()
        .w_full()
        .child(when(move || !through.get(), move || proxy_section(&draft)))
        .into_element()
}

fn proxy_section(draft: &Draft) -> AnyElement {
    let state = draft.state;
    let on = computed(move || state.with(|s| s.as_ref().is_some_and(|s| s.socks)));
    let set = draft.setter(Field::Socks);
    let toggle = row(t!("SOCKS5")).trailing(
        switch(move || on.get(), set)
            .label(t!("SOCKS5"))
            .test_id("connection-form-socks"),
    );
    let rows = {
        let draft = draft.clone();
        move || proxy_rows(&draft)
    };
    section()
        .header(t!("PROXY"))
        .item(expanding(toggle, on, rows), Inset::Content)
        .footer(t!("Proxies SSH only; mosh's UDP goes direct."))
        .test_id("connection-form-proxy")
        .into_element()
}

fn proxy_rows(draft: &Draft) -> Vec<AnyElement> {
    let (host, port) = (element_ref(), element_ref());
    vec![
        field(
            t!("Proxy Host"),
            text_input()
                .mono()
                .keyboard(KeyboardType::Url)
                .default_value(start(draft, |s| s.socks_host.clone()))
                .placeholder("127.0.0.1")
                .element_ref(&host)
                .next(&port)
                .on_change(draft.setter(Field::SocksHost))
                .on_blur(leave(draft, |c| c.proxy_host = true)),
        )
        .error({
            let (state, checked) = (draft.state, draft.checked);
            move || {
                checked
                    .with(|c| c.proxy_host)
                    .then(|| state.with(|s| s.as_ref().and_then(proxy_host_problem)))
                    .flatten()
                    .map(|problem| SharedString::from(problem.words()))
            }
        })
        .test_id("connection-form-proxy-host")
        .into_element(),
        field(
            t!("Proxy Port"),
            number_input()
                .leading()
                .default_value(start(draft, |s| s.socks_port.clone()))
                .placeholder("1080")
                .element_ref(&port)
                .on_change(draft.setter(Field::SocksPort))
                .on_blur(leave(draft, |c| c.proxy_port = true)),
        )
        .error(error_once(
            draft.state,
            draft.checked,
            |c| c.proxy_port,
            proxy_port_is_wrong,
            port_words,
        ))
        .test_id("connection-form-proxy-port")
        .into_element(),
    ]
}

// --- ADVANCED ---------------------------------------------------------------------------

fn advanced(draft: &Draft) -> AnyElement {
    let state = draft.state;
    let mux = computed(move || state.with(|s| s.as_ref().map(|s| s.mux).unwrap_or_default()));
    let pick = draft.setter(Field::Mux);
    // A new field for each multiplexer (tmux's and herdr's paths are two
    // fields of the draft; an input carried across would keep the other
    // one's text, NSH-GAPS #12), from the draft as it is then.
    let path = {
        let draft = draft.clone();
        move || {
            let draft = draft.clone();
            untracked(move || {
                let (label, id, read, write): (_, _, fn(&FormState) -> String, _) =
                    match mux.get_untracked() {
                        Mux::Tmux => (
                            t!("tmux path"),
                            "connection-form-tmux-path",
                            |s| s.tmux_path.clone(),
                            Field::TmuxPath as fn(String) -> Field,
                        ),
                        Mux::Herdr => (
                            t!("herdr path"),
                            "connection-form-herdr-path",
                            |s| s.herdr_path.clone(),
                            Field::HerdrPath as fn(String) -> Field,
                        ),
                        Mux::None => return view().into_element(),
                    };
                view()
                    .w_full()
                    .child(separator(Inset::Content.points()))
                    .child(
                        field(
                            label,
                            text_input()
                                .mono()
                                .default_value(start(&draft, read))
                                .placeholder(t!("Automatic"))
                                .on_change(draft.setter(write)),
                        )
                        .layout(FieldLayout::Stacked)
                        .test_id(id),
                    )
                    .into_element()
            })
        }
    };
    let picked = move || match mux.get() {
        Mux::None => 0,
        Mux::Tmux => 1,
        Mux::Herdr => 2,
    };
    let multiplexer = select(
        t!("Multiplexer"),
        Mux::ALL.map(|m| option(m.id(), m.label()).detail(m.subtitle())),
        move || mux.get().id().into(),
        move |id| {
            if let Some(m) = Mux::ALL.into_iter().find(|m| m.id() == &*id) {
                pick(m);
            }
        },
    )
    .test_id("multiplexer-picker");
    let emoji_field = field(
        t!("Emoji"),
        text_input()
            .default_value(start(draft, |s| s.emoji.clone()))
            .placeholder("🐳")
            .max_length(32)
            .on_change(draft.setter(Field::Emoji))
            .on_blur(leave(draft, |c| c.emoji = true)),
    )
    .description(t!(
        "Shows on the host's mark in place of its key's pattern."
    ))
    .error(error_once(
        state,
        draft.checked,
        |c| c.emoji,
        emoji_is_wrong,
        emoji_words,
    ))
    .test_id("connection-form-emoji");
    section()
        .header(t!("ADVANCED"))
        .item(
            view()
                .w_full()
                .child(multiplexer)
                .child(remount(picked, path)),
            Inset::Content,
        )
        .item(emoji_field, Inset::Content)
        .footer(t!(
            "If the host doesn't have the multiplexer you pick, Moshpit says so and opens a plain shell; it never switches to the other."
        ))
        .test_id("connection-form-advanced")
        .into_element()
}

// --- DELETE -----------------------------------------------------------------------------

/// Editing: deleting the connection, which the host confirms.
fn delete(draft: &Draft) -> AnyElement {
    let tell = draft.tell.clone();
    section()
        .row(
            row(t!("Delete connection…"))
                .tone(RowTone::Destructive)
                .on_press(move || tell(json!({"ev": "delete"})))
                .test_id("connection-form-delete"),
        )
        .into_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn sample() -> FormState {
        FormState {
            editing: true,
            name: "studio".into(),
            host: "192.0.2.22".into(),
            port: "22".into(),
            username: "cluas".into(),
            auth: Auth::Key,
            key: Some(KeyChoice {
                id: "k1".into(),
                label: "laptop · ED25519".into(),
            }),
            mosh: true,
            udp_range: "60000 – 61000".into(),
            predict_mode: ConnectionPredict::Settings,
            socks_port: "1080".into(),
            mux: Mux::Herdr,
            ..FormState::default()
        }
    }

    #[test]
    fn messages_round_trip_and_say_why_not() {
        let message = Message::Form(Box::new(sample()));
        assert_eq!(Message::parse(&message.to_json()), Ok(message));
        // A host that sends a secret is refused: the page takes only
        // whether there is one (NSH-GAPS #11).
        for (key, value) in [
            ("password", json!("hunter2")),
            ("pem", json!("-----BEGIN OPENSSH PRIVATE KEY-----")),
        ] {
            let mut secret: serde_json::Value =
                serde_json::from_str(&Message::Form(Box::new(sample())).to_json()).unwrap();
            secret[key] = value.clone();
            assert!(
                Message::parse(&secret.to_string())
                    .unwrap_err()
                    .contains(key),
                "{key}"
            );
            let mut inside: serde_json::Value =
                serde_json::from_str(&Message::Form(Box::new(sample())).to_json()).unwrap();
            inside["secrets"][key] = value;
            assert!(
                Message::parse(&inside.to_string()).is_err(),
                "secrets.{key}"
            );
        }
        let mut bad: serde_json::Value =
            serde_json::from_str(&Message::Form(Box::new(sample())).to_json()).unwrap();
        bad["mux"] = json!("screen");
        assert!(
            Message::parse(&bad.to_string())
                .unwrap_err()
                .contains("screen")
        );
        bad["mux"] = json!("tmux");
        bad["auth"] = json!("token");
        assert!(
            Message::parse(&bad.to_string())
                .unwrap_err()
                .contains("token")
        );
        assert!(Message::parse(r#"{"op":"save"}"#).is_err());
    }

    #[test]
    fn a_failed_save_round_trips_and_carries_no_secret() {
        let failure = SaveFailure {
            secret: Some(Auth::Key),
            reason: "Keychain interaction not allowed".into(),
            retry: true,
        };
        // What it says needs the screen's translations: the headless tests
        // read it on screen.
        let message = Message::Failed(failure);
        assert_eq!(Message::parse(&message.to_json()), Ok(message));
        let refused = Message::Failed(SaveFailure {
            secret: None,
            reason: "Could not save".into(),
            retry: false,
        });
        assert_eq!(Message::parse(&refused.to_json()), Ok(refused));
        assert!(
            Message::parse(r#"{"op":"failed","reason":"x","retry":true,"password":"hunter2"}"#)
                .is_err(),
            "a failure carries no secret"
        );
    }

    #[test]
    fn a_port_is_a_whole_number_from_1_to_65535() {
        for (text, port) in [
            ("", Some(22)),
            ("  ", Some(22)),
            ("22", Some(22)),
            ("1", Some(1)),
            ("65535", Some(65535)),
            ("0022", Some(22)),
            (" 2222\n", Some(2222)),
            ("0", None),
            ("65536", None),
            ("70000", None),
            ("99999999999999999999", None),
            ("abc", None),
            ("22a", None),
            ("-22", None),
            ("+22", None),
            ("2 2", None),
            ("22.0", None),
            ("２２", None),
            ("\u{a0}22", None),
        ] {
            assert_eq!(super::port(text, 22), port, "{text:?}");
        }
        assert_eq!(super::port("", DEFAULT_PROXY_PORT), Some(1080));
        let mut state = sample();
        state.port = "70000".into();
        assert!(!can_save(&state), "70000 is no port");
        state.port = String::new();
        assert!(can_save(&state), "empty is 22");
        state.socks = true;
        state.socks_port = "x".into();
        assert!(!can_save(&state), "x is no proxy port");
        state.socks = false;
        assert!(can_save(&state), "the proxy off, its port is not asked");
    }

    #[test]
    fn edits_as_the_host_reads_them() {
        assert_eq!(
            Field::Name("box".into()).event(),
            json!({"ev": "set", "key": "name", "value": "box"})
        );
        assert_eq!(
            Field::Mux(Mux::None).event(),
            json!({"ev": "set", "key": "mux", "value": "none"})
        );
        assert_eq!(
            Field::PredictMode(ConnectionPredict::Never).event(),
            json!({"ev": "set", "key": "predictMode", "value": "never"})
        );
        assert_eq!(
            Field::Auth(Auth::Password).event(),
            json!({"ev": "set", "key": "auth", "value": "password"})
        );
        let mut state = sample();
        Field::Host(String::new()).apply(&mut state);
        assert!(!can_save(&state), "a host is needed");
        Field::Host("h".into()).apply(&mut state);
        assert!(can_save(&state));
        // A key connection: a key picked, pasted or kept.
        state.key = None;
        assert!(!can_save(&state), "a key connection with no key");
        state.secrets.pem = true;
        assert!(can_save(&state));
        state.secrets.pem = false;
        state.secrets.stored_key = true;
        assert!(can_save(&state));
        state.secrets.stored_key = false;
        state.secrets.stored_password = true;
        assert!(!can_save(&state), "a password kept is no key");
        // A password connection: a password typed, kept, or none (asked
        // when it connects, if the host wants one).
        state.auth = Auth::Password;
        assert!(can_save(&state), "the password it keeps");
        state.secrets = Secrets::default();
        assert!(can_save(&state), "a password connection with no password");
        state.secrets.password = true;
        assert!(can_save(&state));
    }

    /// B550: an unnamed saved connection is named as its list names it,
    /// `user@host`: the warning said “” for it.
    #[test]
    fn a_duplicate_of_an_unnamed_connection_names_it_by_its_address() {
        let mut state = sample();
        state.name = String::new();
        state.others = vec![Other {
            name: String::new(),
            user: "cluas".into(),
            host: "192.0.2.22".into(),
            port: 22,
        }];
        assert_eq!(
            duplicate(&state),
            Some(Duplicate::Address("cluas@192.0.2.22".into()))
        );
    }

    /// B606: the proxy's host holds a host, as the host field does (B517);
    /// a proxy app's address pasted whole never resolved.
    #[test]
    fn the_proxy_host_is_just_a_host() {
        let proxied = |host: &str| FormState {
            socks: true,
            socks_host: host.into(),
            ..sample()
        };
        for pasted in [
            "127.0.0.1:1080",
            "socks5://127.0.0.1:1080",
            "me@proxy.local",
            "proxy local",
        ] {
            assert_eq!(
                proxy_host_problem(&proxied(pasted)),
                Some(HostProblem::NotJustAHost),
                "{pasted}"
            );
            assert!(!can_save(&proxied(pasted)), "{pasted}");
        }
        for host in ["127.0.0.1", " proxy.local ", "::1"] {
            assert_eq!(proxy_host_problem(&proxied(host)), None, "{host}");
        }
        assert_eq!(
            proxy_host_problem(&proxied("  ")),
            Some(HostProblem::Empty),
            "empty, as before (B511)"
        );
        let off = FormState {
            socks: false,
            ..proxied("127.0.0.1:1080")
        };
        assert_eq!(proxy_host_problem(&off), None, "no proxy, nothing to check");
    }

    #[test]
    fn parse_ssh_target_splits_compound_inputs_and_ignores_bare_hosts() {
        assert_eq!(
            parse_ssh_target("dev@gpu-01.example.com"),
            Some(ParsedTarget {
                host: "gpu-01.example.com".into(),
                user: Some("dev".into()),
                port: None,
            })
        );
        assert_eq!(
            parse_ssh_target("dev@gpu-01.example.com:2222"),
            Some(ParsedTarget {
                host: "gpu-01.example.com".into(),
                user: Some("dev".into()),
                port: Some("2222".into()),
            })
        );
        assert_eq!(
            parse_ssh_target("ssh://admin@192.0.2.10:2200/home"),
            Some(ParsedTarget {
                host: "192.0.2.10".into(),
                user: Some("admin".into()),
                port: Some("2200".into()),
            })
        );
        assert_eq!(
            parse_ssh_target("ssh -p 2222 -i ~/.ssh/id_ed25519 root@box.lan"),
            Some(ParsedTarget {
                host: "box.lan".into(),
                user: Some("root".into()),
                port: Some("2222".into()),
            })
        );
        assert_eq!(
            parse_ssh_target("ssh dev@box.lan -p2200"),
            Some(ParsedTarget {
                host: "box.lan".into(),
                user: Some("dev".into()),
                port: Some("2200".into()),
            })
        );
        assert_eq!(
            parse_ssh_target("[2001:db8::7]:2222"),
            Some(ParsedTarget {
                host: "2001:db8::7".into(),
                user: None,
                port: Some("2222".into()),
            })
        );
        assert_eq!(
            parse_ssh_target("box.lan:2222"),
            Some(ParsedTarget {
                host: "box.lan".into(),
                user: None,
                port: Some("2222".into()),
            })
        );
        for bare_or_invalid in [
            "example.com",
            "2001:db8::7",
            "dev@",
            "@box",
            "box:",
            "box:99999",
            "my box",
            "",
        ] {
            assert_eq!(
                parse_ssh_target(bare_or_invalid),
                None,
                "{bare_or_invalid:?}"
            );
        }
    }

    #[test]
    fn name_is_optional_for_form_submit_while_can_save_keeps_contract() {
        let mut state = sample();
        state.name = String::new();
        assert!(!can_save(&state), "shared can_save still requires a name");
        assert!(
            can_submit(&state),
            "form UI lets empty name default to host"
        );
        state.host = "   ".into();
        assert!(!can_submit(&state), "host is still required");
    }

    #[test]
    fn advanced_options_drawer_stays_collapsed_for_clean_new_draft() {
        let fresh = FormState {
            port: "22".into(),
            socks_port: "1080".into(),
            mux: Mux::Tmux,
            ..FormState::default()
        };
        assert!(!has_advanced_options(&fresh));
        let mut with_via = fresh.clone();
        with_via.via = "B1".into();
        assert!(has_advanced_options(&with_via));
        let mut with_emoji = fresh;
        with_emoji.emoji = "🐳".into();
        assert!(has_advanced_options(&with_emoji));
    }
}

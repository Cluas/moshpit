//! Live per-pane observer for DEC private mode sequences (`CSI ? ... h/l`)
//! in `%output` streams so alt-screen and mouse-tracking transitions update
//! scroll routing immediately without sending extra tmux commands.

const MAX_PARAMS: usize = 16;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum State {
    #[default]
    Ground,
    Esc,
    CsiStart,
    CsiPrivate {
        params: [u16; MAX_PARAMS],
        count: u8,
        current: u16,
        has_digit: bool,
        overflow: bool,
    },
}

/// Tracks live alt-screen (`47`/`1047`/`1049`) and mouse reporting
/// (`1000`/`1002`/`1003`) modes from a pane's `%output` byte stream.
#[derive(Debug, Default, Clone)]
pub(super) struct PaneModeWatcher {
    state: State,
    alt_screen: bool,
    mouse_mask: u8,
    authoritative_mouse: bool,
}

impl PaneModeWatcher {
    const MOUSE_1000: u8 = 1 << 0;
    const MOUSE_1002: u8 = 1 << 1;
    const MOUSE_1003: u8 = 1 << 2;

    pub(super) fn wants_mouse(&self) -> bool {
        self.mouse_mask != 0 || self.authoritative_mouse
    }

    pub(super) fn alt_screen(&self) -> bool {
        self.alt_screen
    }

    /// Reconciles live-observed modes with an authoritative tmux query reply
    /// (`#{mouse_any_flag} #{alternate_on}` or initial discovery).
    pub(super) fn sync_from_authoritative(&mut self, wants_mouse: bool, alt_screen: bool) {
        self.alt_screen = alt_screen;
        if !wants_mouse {
            self.mouse_mask = 0;
            self.authoritative_mouse = false;
        } else if self.mouse_mask == 0 {
            self.authoritative_mouse = true;
        }
    }

    /// Feeds raw pane bytes (`%output` payload) and returns `true` when at least
    /// one tracked alt-screen or mouse-reporting mode toggle (`h`/`l`) was parsed.
    pub(super) fn feed(&mut self, bytes: &[u8]) -> bool {
        let mut changed = false;
        let mut i = 0;
        while i < bytes.len() {
            if self.state == State::Ground {
                // Fast path: skip plain text bursts with SIMD until the next ESC.
                let Some(offset) = memchr::memchr(0x1b, &bytes[i..]) else {
                    break;
                };
                self.state = State::Esc;
                i += offset + 1;
                continue;
            }

            let byte = bytes[i];
            i += 1;

            match byte {
                // CAN / SUB abort any escape sequence immediately.
                0x18 | 0x1a => {
                    self.state = State::Ground;
                    continue;
                }
                // ESC starts a new escape sequence regardless of prior state.
                0x1b => {
                    self.state = State::Esc;
                    continue;
                }
                _ => {}
            }

            match self.state {
                State::Ground => {}
                State::Esc => {
                    self.state = if byte == b'[' {
                        State::CsiStart
                    } else {
                        State::Ground
                    };
                }
                State::CsiStart => {
                    self.state = if byte == b'?' {
                        State::CsiPrivate {
                            params: [0; MAX_PARAMS],
                            count: 0,
                            current: 0,
                            has_digit: false,
                            overflow: false,
                        }
                    } else {
                        State::Ground
                    };
                }
                State::CsiPrivate {
                    mut params,
                    mut count,
                    mut current,
                    mut has_digit,
                    mut overflow,
                } => match byte {
                    b'0'..=b'9' => {
                        match current
                            .checked_mul(10)
                            .and_then(|v| v.checked_add(u16::from(byte - b'0')))
                        {
                            Some(value) => current = value,
                            None => {
                                current = u16::MAX;
                                overflow = true;
                            }
                        }
                        has_digit = true;
                        self.state = State::CsiPrivate {
                            params,
                            count,
                            current,
                            has_digit,
                            overflow,
                        };
                    }
                    b';' => {
                        if has_digit && !overflow && usize::from(count) < MAX_PARAMS {
                            params[usize::from(count)] = current;
                            count += 1;
                        }
                        self.state = State::CsiPrivate {
                            params,
                            count,
                            current: 0,
                            has_digit: false,
                            overflow: false,
                        };
                    }
                    b'h' | b'l' => {
                        if has_digit && !overflow && usize::from(count) < MAX_PARAMS {
                            params[usize::from(count)] = current;
                            count += 1;
                        }
                        let enable = byte == b'h';
                        for &mode in &params[..usize::from(count)] {
                            if self.apply_mode(mode, enable) {
                                changed = true;
                            }
                        }
                        self.state = State::Ground;
                    }
                    _ => {
                        self.state = State::Ground;
                    }
                },
            }
        }
        changed
    }

    fn apply_mode(&mut self, mode: u16, enable: bool) -> bool {
        match mode {
            47 | 1047 | 1049 => {
                self.alt_screen = enable;
                true
            }
            1000 | 1002 | 1003 => {
                let bit = match mode {
                    1000 => Self::MOUSE_1000,
                    1002 => Self::MOUSE_1002,
                    1003 => Self::MOUSE_1003,
                    _ => return false,
                };
                if enable {
                    self.mouse_mask |= bit;
                    self.authoritative_mouse = false;
                } else {
                    self.mouse_mask &= !bit;
                    if self.mouse_mask == 0 {
                        self.authoritative_mouse = false;
                    }
                }
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PaneModeWatcher;

    #[test]
    fn tracks_split_combined_and_partial_decset_decrst() {
        let mut w = PaneModeWatcher::default();
        assert!(!w.feed(b"plain text"));
        assert!(!w.feed(b"\x1b[?104"));
        assert!(w.feed(b"9h\x1b[?100"));
        assert!(w.alt_screen());
        assert!(!w.wants_mouse());
        assert!(w.feed(b"2;1003;1006h"));
        assert!(w.wants_mouse());
        assert!(w.feed(b"\x1b[?1002l"));
        assert!(w.wants_mouse(), "1003 remains active");
        assert!(w.feed(b"\x1b[?1003;1049l"));
        assert!(!w.wants_mouse());
        assert!(!w.alt_screen());
    }

    #[test]
    fn aborts_on_can_sub_and_restarts_on_esc() {
        let mut w = PaneModeWatcher::default();
        assert!(!w.feed(b"\x1b[?1049\x18h"));
        assert!(!w.alt_screen());
        assert!(w.feed(b"\x1b[?100\x1b[?1049h"));
        assert!(w.alt_screen());
        assert!(!w.wants_mouse());
    }

    #[test]
    fn reconciles_with_authoritative_flags() {
        let mut w = PaneModeWatcher::default();
        w.sync_from_authoritative(true, true);
        assert!(w.wants_mouse());
        assert!(w.alt_screen());

        // Enabling 1002 and then disabling it clears authoritative_mouse too
        // once all tracked mouse modes are turned off.
        assert!(w.feed(b"\x1b[?1002h\x1b[?1002l"));
        assert!(!w.wants_mouse());
    }

    #[test]
    fn fast_path_handles_plain_text_split_esc_doubles_and_aborts() {
        let mut w = PaneModeWatcher::default();
        assert!(!w.feed(b"yyyyyyyyyyyyyyyy\r\nplain output without esc"));
        assert!(!w.alt_screen());
        assert!(!w.wants_mouse());

        // ESC at chunk end splits cleanly onto the next chunk.
        assert!(!w.feed(b"prefix text\x1b"));
        assert!(w.feed(b"[?1049h suffix text"));
        assert!(w.alt_screen());

        // Consecutive ESC resets cleanly into the second CSI sequence.
        assert!(w.feed(b"\x1b\x1b[?1049l"));
        assert!(!w.alt_screen());

        // CAN/SUB abort followed by plain text re-enters Ground fast path and parses later modes.
        assert!(!w.feed(b"\x1b[?1000\x1aplain tail before mode"));
        assert!(!w.wants_mouse());
        assert!(w.feed(b"more plain text\x1b[?1049hdone"));
        assert!(w.alt_screen());
    }
}

//! Translates GPUI keystrokes into raw PTY byte sequences.

use gpui::{Keystroke, Modifiers};

/// Encodes a mouse click, release, motion, or wheel event in SGR (`\x1b[<b;x;yM/m`)
/// or legacy X10 (`\x1b[Mbxy`) format for TUI apps with mouse reporting enabled.
pub fn encode_mouse_event(
    button: u8,
    col: usize,
    row: usize,
    pressed: bool,
    modifiers: Modifiers,
    sgr: bool,
) -> Option<Vec<u8>> {
    let mut mod_bits = 0u8;
    if modifiers.shift {
        mod_bits |= 4;
    }
    if modifiers.alt {
        mod_bits |= 8;
    }
    if modifiers.control {
        mod_bits |= 16;
    }
    if sgr {
        let cb = button | mod_bits;
        let suffix = if pressed { 'M' } else { 'm' };
        Some(format!("\x1b[<{cb};{};{}{suffix}", col + 1, row + 1).into_bytes())
    } else if col < 223 && row < 223 {
        let cb = if pressed { button | mod_bits } else { 3 | mod_bits };
        Some(vec![
            0x1b,
            b'[',
            b'M',
            cb.saturating_add(32),
            (col as u8).saturating_add(33),
            (row as u8).saturating_add(33),
        ])
    } else {
        None
    }
}

pub fn encode_keystroke(ks: &Keystroke, app_cursor_mode: bool) -> Option<Vec<u8>> {
    // Let macOS Command shortcuts pass through to GPUI app bindings.
    if ks.modifiers.platform {
        return None;
    }

    let ctrl = ks.modifiers.control;
    let alt = ks.modifiers.alt;
    let shift = ks.modifiers.shift;
    let key = ks.key.as_str();

    // Modified xterm arrow/home/end/nav helper parameter.
    let mod_param = xterm_modifier(shift, alt, ctrl);

    match key {
        "enter" | "return" => return Some(prefix_alt(alt, b"\r")),
        "backspace" => {
            if alt {
                return Some(vec![0x1b, 0x7f]);
            }
            if ctrl {
                return Some(vec![0x08]);
            }
            return Some(vec![0x7f]);
        }
        "tab" => {
            if shift {
                return Some(b"\x1b[Z".to_vec());
            }
            return Some(prefix_alt(alt, b"\t"));
        }
        "escape" => return Some(vec![0x1b]),
        "space" => {
            if ctrl {
                return Some(vec![0x00]);
            }
            return Some(prefix_alt(alt, b" "));
        }
        "up" => return Some(encode_cursor_key(b'A', app_cursor_mode, mod_param)),
        "down" => return Some(encode_cursor_key(b'B', app_cursor_mode, mod_param)),
        "right" => return Some(encode_cursor_key(b'C', app_cursor_mode, mod_param)),
        "left" => return Some(encode_cursor_key(b'D', app_cursor_mode, mod_param)),
        "home" => return Some(encode_home_end(b'H', app_cursor_mode, mod_param)),
        "end" => return Some(encode_home_end(b'F', app_cursor_mode, mod_param)),
        "insert" => return Some(encode_tilde(2, mod_param)),
        "delete" => return Some(encode_tilde(3, mod_param)),
        "pageup" => return Some(encode_tilde(5, mod_param)),
        "pagedown" => return Some(encode_tilde(6, mod_param)),
        "f1" => return Some(encode_ss3_or_mod(b'P', mod_param)),
        "f2" => return Some(encode_ss3_or_mod(b'Q', mod_param)),
        "f3" => return Some(encode_ss3_or_mod(b'R', mod_param)),
        "f4" => return Some(encode_ss3_or_mod(b'S', mod_param)),
        "f5" => return Some(encode_tilde(15, mod_param)),
        "f6" => return Some(encode_tilde(17, mod_param)),
        "f7" => return Some(encode_tilde(18, mod_param)),
        "f8" => return Some(encode_tilde(19, mod_param)),
        "f9" => return Some(encode_tilde(20, mod_param)),
        "f10" => return Some(encode_tilde(21, mod_param)),
        "f11" => return Some(encode_tilde(23, mod_param)),
        "f12" => return Some(encode_tilde(24, mod_param)),
        _ => {}
    }

    if ctrl
        && let Some(byte) = encode_ctrl_byte(key)
    {
        return Some(if alt { vec![0x1b, byte] } else { vec![byte] });
    }

    if alt {
        // Prefer base ASCII key for Option+letter so Option+f sends ESC f in shells.
        if key.len() == 1 {
            let mut out = vec![0x1b];
            out.extend_from_slice(key.as_bytes());
            return Some(out);
        }
        if let Some(ch) = ks.key_char.as_deref()
            && !ch.is_empty()
        {
            let mut out = vec![0x1b];
            out.extend_from_slice(ch.as_bytes());
            return Some(out);
        }
    }

    if let Some(ch) = ks.key_char.as_deref()
        && !ch.is_empty()
    {
        return Some(ch.as_bytes().to_vec());
    }

    if key.chars().count() == 1 {
        let mut s = key.to_string();
        if shift {
            s = s.to_uppercase();
        }
        return Some(s.into_bytes());
    }

    None
}

fn xterm_modifier(shift: bool, alt: bool, ctrl: bool) -> Option<u8> {
    let mut code = 1u8;
    if shift {
        code += 1;
    }
    if alt {
        code += 2;
    }
    if ctrl {
        code += 4;
    }
    (code > 1).then_some(code)
}

fn encode_cursor_key(final_byte: u8, app_cursor: bool, mod_param: Option<u8>) -> Vec<u8> {
    if let Some(m) = mod_param {
        format!("\x1b[1;{m}{}", final_byte as char).into_bytes()
    } else if app_cursor {
        vec![0x1b, b'O', final_byte]
    } else {
        vec![0x1b, b'[', final_byte]
    }
}

fn encode_home_end(final_byte: u8, app_cursor: bool, mod_param: Option<u8>) -> Vec<u8> {
    encode_cursor_key(final_byte, app_cursor, mod_param)
}

fn encode_ss3_or_mod(final_byte: u8, mod_param: Option<u8>) -> Vec<u8> {
    if let Some(m) = mod_param {
        format!("\x1b[1;{m}{}", final_byte as char).into_bytes()
    } else {
        vec![0x1b, b'O', final_byte]
    }
}

fn encode_tilde(code: u8, mod_param: Option<u8>) -> Vec<u8> {
    if let Some(m) = mod_param {
        format!("\x1b[{code};{m}~").into_bytes()
    } else {
        format!("\x1b[{code}~").into_bytes()
    }
}

fn prefix_alt(alt: bool, bytes: &[u8]) -> Vec<u8> {
    if alt {
        let mut out = Vec::with_capacity(1 + bytes.len());
        out.push(0x1b);
        out.extend_from_slice(bytes);
        out
    } else {
        bytes.to_vec()
    }
}

fn encode_ctrl_byte(key: &str) -> Option<u8> {
    if key.len() == 1 {
        let b = key.as_bytes()[0].to_ascii_lowercase();
        return match b {
            b'a'..=b'z' => Some(b - b'a' + 1),
            b'@' | b' ' | b'2' => Some(0x00),
            b'[' | b'3' => Some(0x1b),
            b'\\' | b'4' => Some(0x1c),
            b']' | b'5' => Some(0x1d),
            b'^' | b'6' | b'~' => Some(0x1e),
            b'_' | b'/' | b'-' | b'7' => Some(0x1f),
            b'?' | b'8' => Some(0x7f),
            _ => None,
        };
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn ks(key: &str, key_char: Option<&str>, modifiers: Modifiers) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: key_char.map(ToString::to_string),
        }
    }

    #[test]
    fn encodes_ctrl_sequences() {
        let ctrl = Modifiers {
            control: true,
            ..Default::default()
        };
        assert_eq!(encode_keystroke(&ks("c", None, ctrl), false), Some(vec![0x03]));
        assert_eq!(encode_keystroke(&ks("d", None, ctrl), false), Some(vec![0x04]));
        assert_eq!(encode_keystroke(&ks("z", None, ctrl), false), Some(vec![0x1a]));
        assert_eq!(encode_keystroke(&ks("[", None, ctrl), false), Some(vec![0x1b]));
        assert_eq!(encode_keystroke(&ks("space", None, ctrl), false), Some(vec![0x00]));
    }

    #[test]
    fn encodes_arrows_normal_and_app_cursor() {
        let none = Modifiers::default();
        assert_eq!(
            encode_keystroke(&ks("up", None, none), false),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            encode_keystroke(&ks("up", None, none), true),
            Some(b"\x1bOA".to_vec())
        );
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            encode_keystroke(&ks("right", None, shift), false),
            Some(b"\x1b[1;2C".to_vec())
        );
    }

    #[test]
    fn encodes_shift_tab_and_alt_letter() {
        let shift = Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            encode_keystroke(&ks("tab", None, shift), false),
            Some(b"\x1b[Z".to_vec())
        );
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        assert_eq!(
            encode_keystroke(&ks("f", Some("ƒ"), alt), false),
            Some(b"\x1bf".to_vec())
        );
    }

    #[test]
    fn ignores_cmd_shortcuts() {
        let cmd = Modifiers {
            platform: true,
            ..Default::default()
        };
        assert_eq!(encode_keystroke(&ks("t", None, cmd), false), None);
        assert_eq!(encode_keystroke(&ks("d", None, cmd), false), None);
        assert_eq!(encode_keystroke(&ks("c", None, cmd), false), None);
    }

    #[test]
    fn encodes_unicode_key_char() {
        assert_eq!(
            encode_keystroke(&ks("a", Some("é"), Modifiers::default()), false),
            Some("é".as_bytes().to_vec())
        );
    }

    #[test]
    fn encodes_mouse_sgr_and_legacy_x10() {
        let none = Modifiers::default();
        assert_eq!(
            encode_mouse_event(0, 4, 9, true, none, true),
            Some(b"\x1b[<0;5;10M".to_vec())
        );
        assert_eq!(
            encode_mouse_event(0, 4, 9, false, none, true),
            Some(b"\x1b[<0;5;10m".to_vec())
        );
        let shift_ctrl = Modifiers {
            shift: true,
            control: true,
            ..Default::default()
        };
        assert_eq!(
            encode_mouse_event(64, 0, 0, true, shift_ctrl, true),
            Some(b"\x1b[<84;1;1M".to_vec())
        );
        assert_eq!(
            encode_mouse_event(0, 0, 0, true, none, false),
            Some(vec![0x1b, b'[', b'M', 32, 33, 33])
        );
        assert_eq!(
            encode_mouse_event(0, 0, 0, false, none, false),
            Some(vec![0x1b, b'[', b'M', 35, 33, 33])
        );
        assert_eq!(encode_mouse_event(0, 223, 0, true, none, false), None);
    }
}

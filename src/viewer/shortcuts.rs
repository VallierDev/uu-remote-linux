//! Configurable shortcut routing for the Wayland viewer: local-first with a remote whitelist,
//! and remote-first with a local blacklist. Chords are physical keys plus Ctrl/Alt/Shift/Super;
//! never log chord names or key events.
use sdl2::keyboard::{Mod, Scancode};
use serde_json::Value;
use std::fmt;
use std::time::{Duration, Instant};

pub const MOD_CTRL: u8 = 1;
pub const MOD_ALT: u8 = 2;
pub const MOD_SHIFT: u8 = 4;
pub const MOD_SUPER: u8 = 8;

const KEYS: &[(&str, Scancode)] = &[
    ("A", Scancode::A), ("B", Scancode::B), ("C", Scancode::C), ("D", Scancode::D),
    ("E", Scancode::E), ("F", Scancode::F), ("G", Scancode::G), ("H", Scancode::H),
    ("I", Scancode::I), ("J", Scancode::J), ("K", Scancode::K), ("L", Scancode::L),
    ("M", Scancode::M), ("N", Scancode::N), ("O", Scancode::O), ("P", Scancode::P),
    ("Q", Scancode::Q), ("R", Scancode::R), ("S", Scancode::S), ("T", Scancode::T),
    ("U", Scancode::U), ("V", Scancode::V), ("W", Scancode::W), ("X", Scancode::X),
    ("Y", Scancode::Y), ("Z", Scancode::Z),
    ("0", Scancode::Num0), ("1", Scancode::Num1), ("2", Scancode::Num2),
    ("3", Scancode::Num3), ("4", Scancode::Num4), ("5", Scancode::Num5),
    ("6", Scancode::Num6), ("7", Scancode::Num7), ("8", Scancode::Num8),
    ("9", Scancode::Num9),
    ("F1", Scancode::F1), ("F2", Scancode::F2), ("F3", Scancode::F3), ("F4", Scancode::F4),
    ("F5", Scancode::F5), ("F6", Scancode::F6), ("F7", Scancode::F7), ("F8", Scancode::F8),
    ("F9", Scancode::F9), ("F10", Scancode::F10), ("F11", Scancode::F11), ("F12", Scancode::F12),
    ("F13", Scancode::F13), ("F14", Scancode::F14), ("F15", Scancode::F15), ("F16", Scancode::F16),
    ("F17", Scancode::F17), ("F18", Scancode::F18), ("F19", Scancode::F19), ("F20", Scancode::F20),
    ("F21", Scancode::F21), ("F22", Scancode::F22), ("F23", Scancode::F23), ("F24", Scancode::F24),
    ("Return", Scancode::Return), ("Escape", Scancode::Escape), ("Backspace", Scancode::Backspace),
    ("Tab", Scancode::Tab), ("Space", Scancode::Space), ("Minus", Scancode::Minus),
    ("Equals", Scancode::Equals), ("LeftBracket", Scancode::LeftBracket),
    ("RightBracket", Scancode::RightBracket), ("Backslash", Scancode::Backslash),
    ("NonUsHash", Scancode::NonUsHash), ("NonUsBackslash", Scancode::NonUsBackslash),
    ("Semicolon", Scancode::Semicolon), ("Apostrophe", Scancode::Apostrophe),
    ("Grave", Scancode::Grave), ("Comma", Scancode::Comma), ("Period", Scancode::Period),
    ("Slash", Scancode::Slash), ("CapsLock", Scancode::CapsLock),
    ("PrintScreen", Scancode::PrintScreen), ("ScrollLock", Scancode::ScrollLock),
    ("Pause", Scancode::Pause), ("Insert", Scancode::Insert), ("Home", Scancode::Home),
    ("PageUp", Scancode::PageUp), ("Delete", Scancode::Delete), ("End", Scancode::End),
    ("PageDown", Scancode::PageDown), ("Up", Scancode::Up), ("Down", Scancode::Down),
    ("Left", Scancode::Left), ("Right", Scancode::Right),
    ("NumLockClear", Scancode::NumLockClear), ("KpDivide", Scancode::KpDivide),
    ("KpMultiply", Scancode::KpMultiply), ("KpMinus", Scancode::KpMinus),
    ("KpPlus", Scancode::KpPlus), ("KpEnter", Scancode::KpEnter),
    ("Kp0", Scancode::Kp0), ("Kp1", Scancode::Kp1), ("Kp2", Scancode::Kp2),
    ("Kp3", Scancode::Kp3), ("Kp4", Scancode::Kp4), ("Kp5", Scancode::Kp5),
    ("Kp6", Scancode::Kp6), ("Kp7", Scancode::Kp7), ("Kp8", Scancode::Kp8),
    ("Kp9", Scancode::Kp9), ("KpPeriod", Scancode::KpPeriod),
    ("Application", Scancode::Application), ("Menu", Scancode::Menu),
    ("Mute", Scancode::Mute), ("VolumeUp", Scancode::VolumeUp),
    ("VolumeDown", Scancode::VolumeDown), ("AudioNext", Scancode::AudioNext),
    ("AudioPrev", Scancode::AudioPrev), ("AudioStop", Scancode::AudioStop),
    ("AudioPlay", Scancode::AudioPlay), ("AudioMute", Scancode::AudioMute),
    ("BrightnessDown", Scancode::BrightnessDown), ("BrightnessUp", Scancode::BrightnessUp),
    ("Power", Scancode::Power), ("Sleep", Scancode::Sleep),
];

fn key_from_token(token: &str) -> Option<Scancode> {
    let lower = token.trim().to_ascii_lowercase();
    let alias = match lower.as_str() {
        "enter" | "return" => "Return",
        "esc" | "escape" => "Escape",
        "iso_left_tab" => "Tab",
        "bksp" => "Backspace",
        "spacebar" => "Space",
        "del" => "Delete",
        "ins" => "Insert",
        "caps" | "caps_lock" => "CapsLock",
        "numlock" | "num_lock" => "NumLockClear",
        "scrolllock" | "scroll_lock" => "ScrollLock",
        "pgup" | "prior" | "page_up" => "PageUp",
        "pgdn" | "next" | "page_down" => "PageDown",
        "print" | "prtsc" | "prtscr" | "sysreq" | "sys_req" => "PrintScreen",
        "-" => "Minus",
        "=" | "equal" => "Equals",
        "[" | "bracketleft" => "LeftBracket",
        "]" | "bracketright" => "RightBracket",
        "\\" => "Backslash",
        ";" => "Semicolon",
        "'" => "Apostrophe",
        "`" => "Grave",
        "," => "Comma",
        "." => "Period",
        "/" => "Slash",
        "kp_enter" => "KpEnter",
        "kpadd" | "kp_add" | "kp_plus" => "KpPlus",
        "kpsubtract" | "kp_subtract" | "kp_minus" => "KpMinus",
        "kpmultiply" | "kp_multiply" => "KpMultiply",
        "kpdivide" | "kp_divide" => "KpDivide",
        "kpdecimal" | "kp_decimal" | "kp_period" => "KpPeriod",
        "kp_0" | "kp_insert" => "Kp0",
        "kp_1" | "kp_end" => "Kp1",
        "kp_2" | "kp_down" => "Kp2",
        "kp_3" | "kp_next" | "kp_page_down" => "Kp3",
        "kp_4" | "kp_left" => "Kp4",
        "kp_5" | "kp_begin" => "Kp5",
        "kp_6" | "kp_right" => "Kp6",
        "kp_7" | "kp_home" => "Kp7",
        "kp_8" | "kp_up" => "Kp8",
        "kp_9" | "kp_prior" | "kp_page_up" => "Kp9",
        "compose" | "contextmenu" => "Application",
        "xf86audiolowervolume" | "volumedown" => "VolumeDown",
        "xf86audioraisevolume" | "volumeup" => "VolumeUp",
        "xf86audiomute" => "Mute",
        "xf86audionext" => "AudioNext",
        "xf86audioprev" => "AudioPrev",
        "xf86audioplay" | "xf86audiopause" => "AudioPlay",
        "xf86audiostop" | "xf86audiostream" => "AudioStop",
        "xf86monbrightnessup" => "BrightnessUp",
        "xf86monbrightnessdown" => "BrightnessDown",
        "xf86poweroff" => "Power",
        "xf86sleep" => "Sleep",
        "xf86audiomedia" => "AudioPlay",
        _ => token.trim(),
    };
    KEYS.iter().find(|(name, _)| name.eq_ignore_ascii_case(alias)).map(|(_, code)| *code)
}

fn key_label(code: Scancode) -> Option<&'static str> {
    KEYS.iter().find(|(_, c)| *c == code).map(|(name, _)| *name)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Shortcut {
    pub mods: u8,
    pub key: Scancode,
}

impl Shortcut {
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split('+').map(str::trim).collect();
        if parts.is_empty() || parts.iter().any(|p| p.is_empty()) { return None; }
        let mut mods = 0u8;
        let mut key = None;
        for part in parts {
            let lowered = part.to_ascii_lowercase();
            let bit = match lowered.as_str() {
                "ctrl" | "control" | "ctl" => Some(MOD_CTRL),
                "alt" | "option" | "opt" | "mod1" => Some(MOD_ALT),
                "shift" => Some(MOD_SHIFT),
                "super" | "meta" | "win" | "cmd" | "command" | "gui" | "mod4" => Some(MOD_SUPER),
                _ => None,
            };
            if let Some(bit) = bit {
                if mods & bit != 0 { return None; }
                mods |= bit;
            } else if key.is_some() {
                return None;
            } else {
                key = Some(key_from_token(part)?);
            }
        }
        let key = key?;
        if is_modifier_scancode(key) { return None; }
        Some(Self { mods, key })
    }
    pub fn from_event(code: Scancode, keymod: Mod) -> Option<Self> {
        if is_modifier_scancode(code) { return None; }
        Some(Self { mods: mods_from_sdl(keymod), key: code })
    }
    pub fn xkb_modmask(self) -> u32 {
        xkb_modmask_from_bits(self.mods)
    }
    pub fn evdev_key(self) -> Option<u32> { scancode_to_evdev(self.key).map(u32::from) }
    pub fn can_encode_remote_for(self, mac: bool) -> bool {
        let scan = self.key as i32;
        if mac {
            super::input::mac_keycode(scan).is_some()
        } else {
            super::input::windows_vk(scan).is_some()
        }
    }
    pub fn can_encode_remote(self) -> bool {
        self.can_encode_remote_for(false) || self.can_encode_remote_for(true)
    }
    fn write_config(&self, out: &mut String) {
        if self.mods & MOD_CTRL != 0 { out.push_str("Ctrl+"); }
        if self.mods & MOD_ALT != 0 { out.push_str("Alt+"); }
        if self.mods & MOD_SHIFT != 0 { out.push_str("Shift+"); }
        if self.mods & MOD_SUPER != 0 { out.push_str("Super+"); }
        out.push_str(key_label(self.key).unwrap_or("Key"));
    }
}
impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut text = String::new(); self.write_config(&mut text); f.write_str(&text)
    }
}

pub fn mods_from_sdl(keymod: Mod) -> u8 {
    let mut mods = 0;
    if keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD) { mods |= MOD_CTRL; }
    if keymod.intersects(Mod::LALTMOD | Mod::RALTMOD) { mods |= MOD_ALT; }
    if keymod.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD) { mods |= MOD_SHIFT; }
    if keymod.intersects(Mod::LGUIMOD | Mod::RGUIMOD) { mods |= MOD_SUPER; }
    mods
}
fn phys_mod_mask() -> Mod {
    Mod::LCTRLMOD | Mod::RCTRLMOD | Mod::LALTMOD | Mod::RALTMOD
        | Mod::LSHIFTMOD | Mod::RSHIFTMOD | Mod::LGUIMOD | Mod::RGUIMOD
}
fn scancode_mod_flag(code: Scancode) -> Mod {
    match code {
        Scancode::LCtrl => Mod::LCTRLMOD, Scancode::RCtrl => Mod::RCTRLMOD,
        Scancode::LAlt => Mod::LALTMOD, Scancode::RAlt => Mod::RALTMOD,
        Scancode::LShift => Mod::LSHIFTMOD, Scancode::RShift => Mod::RSHIFTMOD,
        Scancode::LGui => Mod::LGUIMOD, Scancode::RGui => Mod::RGUIMOD,
        _ => Mod::NOMOD,
    }
}
pub fn is_modifier_scancode(code: Scancode) -> bool {
    matches!(code, Scancode::LCtrl | Scancode::RCtrl | Scancode::LShift | Scancode::RShift |
        Scancode::LAlt | Scancode::RAlt | Scancode::LGui | Scancode::RGui)
}
pub fn modifier_bit(code: Scancode) -> Option<u8> {
    match code {
        Scancode::LCtrl | Scancode::RCtrl => Some(MOD_CTRL),
        Scancode::LAlt | Scancode::RAlt => Some(MOD_ALT),
        Scancode::LShift | Scancode::RShift => Some(MOD_SHIFT),
        Scancode::LGui | Scancode::RGui => Some(MOD_SUPER),
        _ => None,
    }
}
pub fn modifier_scancode(bit: u8) -> Option<Scancode> {
    match bit {
        MOD_CTRL => Some(Scancode::LCtrl),
        MOD_ALT => Some(Scancode::LAlt),
        MOD_SHIFT => Some(Scancode::LShift),
        MOD_SUPER => Some(Scancode::LGui),
        _ => None,
    }
}

/// The official Linux client treats these fixed shortcuts specially in local-first mode.
pub fn is_official_system_chord(chord: Shortcut) -> bool {
    if chord.mods & MOD_SUPER != 0 { return true; }
    match chord.key {
        Scancode::Tab => chord.mods == MOD_ALT || chord.mods == (MOD_ALT | MOD_SHIFT),
        Scancode::Escape => chord.mods == MOD_ALT || chord.mods == MOD_CTRL || chord.mods == (MOD_CTRL | MOD_SHIFT),
        Scancode::F4 => chord.mods == MOD_ALT,
        Scancode::PrintScreen => chord.mods == 0,
        _ => false,
    }
}

pub fn scancode_to_evdev(code: Scancode) -> Option<u16> {
    Some(match code {
        Scancode::A => 30, Scancode::B => 48, Scancode::C => 46, Scancode::D => 32,
        Scancode::E => 18, Scancode::F => 33, Scancode::G => 34, Scancode::H => 35,
        Scancode::I => 23, Scancode::J => 36, Scancode::K => 37, Scancode::L => 38,
        Scancode::M => 50, Scancode::N => 49, Scancode::O => 24, Scancode::P => 25,
        Scancode::Q => 16, Scancode::R => 19, Scancode::S => 31, Scancode::T => 20,
        Scancode::U => 22, Scancode::V => 47, Scancode::W => 17, Scancode::X => 45,
        Scancode::Y => 21, Scancode::Z => 44,
        Scancode::Num1 => 2, Scancode::Num2 => 3, Scancode::Num3 => 4,
        Scancode::Num4 => 5, Scancode::Num5 => 6, Scancode::Num6 => 7,
        Scancode::Num7 => 8, Scancode::Num8 => 9, Scancode::Num9 => 10,
        Scancode::Num0 => 11,
        Scancode::Return => 28, Scancode::Escape => 1, Scancode::Backspace => 14,
        Scancode::Tab => 15, Scancode::Space => 57, Scancode::Minus => 12,
        Scancode::Equals => 13, Scancode::LeftBracket => 26, Scancode::RightBracket => 27,
        Scancode::Backslash | Scancode::NonUsHash => 43,
        Scancode::NonUsBackslash => 86,
        Scancode::Semicolon => 39, Scancode::Apostrophe => 40,
        Scancode::Grave => 41, Scancode::Comma => 51, Scancode::Period => 52,
        Scancode::Slash => 53, Scancode::CapsLock => 58, Scancode::PrintScreen => 99,
        Scancode::ScrollLock => 70, Scancode::Pause => 119, Scancode::Insert => 110,
        Scancode::Home => 102, Scancode::PageUp => 104, Scancode::Delete => 111,
        Scancode::End => 107, Scancode::PageDown => 109, Scancode::Up => 103,
        Scancode::Down => 108, Scancode::Left => 105, Scancode::Right => 106,
        Scancode::NumLockClear => 69, Scancode::KpDivide => 98, Scancode::KpMultiply => 55,
        Scancode::KpMinus => 74, Scancode::KpPlus => 78, Scancode::KpEnter => 96,
        Scancode::Kp0 => 82, Scancode::Kp1 => 79, Scancode::Kp2 => 80,
        Scancode::Kp3 => 81, Scancode::Kp4 => 75, Scancode::Kp5 => 76,
        Scancode::Kp6 => 77, Scancode::Kp7 => 71, Scancode::Kp8 => 72,
        Scancode::Kp9 => 73, Scancode::KpPeriod => 83,
        Scancode::F1 => 59, Scancode::F2 => 60, Scancode::F3 => 61, Scancode::F4 => 62,
        Scancode::F5 => 63, Scancode::F6 => 64, Scancode::F7 => 65, Scancode::F8 => 66,
        Scancode::F9 => 67, Scancode::F10 => 68, Scancode::F11 => 87, Scancode::F12 => 88,
        Scancode::F13 => 183, Scancode::F14 => 184, Scancode::F15 => 185, Scancode::F16 => 186,
        Scancode::F17 => 187, Scancode::F18 => 188, Scancode::F19 => 189, Scancode::F20 => 190,
        Scancode::F21 => 191, Scancode::F22 => 192, Scancode::F23 => 193, Scancode::F24 => 194,
        Scancode::LCtrl => 29, Scancode::LShift => 42, Scancode::LAlt => 56, Scancode::LGui => 125,
        Scancode::RCtrl => 97, Scancode::RShift => 54, Scancode::RAlt => 100, Scancode::RGui => 126,
        Scancode::Application => 127, Scancode::Menu => 139,
        Scancode::Mute | Scancode::AudioMute => 113, Scancode::VolumeDown => 114,
        Scancode::VolumeUp => 115, Scancode::AudioNext => 163, Scancode::AudioPlay => 164,
        Scancode::AudioPrev => 165, Scancode::AudioStop => 166, Scancode::BrightnessDown => 224,
        Scancode::BrightnessUp => 225, Scancode::Power => 116, Scancode::Sleep => 142,
        _ => return None,
    })
}

pub fn xkb_modmask_from_bits(mods: u8) -> u32 {
    let mut mask = 0;
    if mods & MOD_SHIFT != 0 { mask |= 1; }
    if mods & MOD_CTRL != 0 { mask |= 4; }
    if mods & MOD_ALT != 0 { mask |= 8; }
    if mods & MOD_SUPER != 0 { mask |= 64; }
    mask
}

/// Whether a queued keydown was produced by our own virtual-keyboard replay rather than the
/// physical keyboard. Replay injects left-side modifiers unless `avoid_left` or `chord.key`
/// selects the right-side counterpart, and sets the exact chord modifiers.
pub fn is_replay_generated_key(chord: Shortcut, code: Scancode, keymod: Mod) -> bool {
    is_replay_generated_key_avoiding(chord, 0, code, keymod)
}

pub fn is_replay_generated_key_avoiding(chord: Shortcut, avoid_left: u8, code: Scancode, keymod: Mod) -> bool {
    let mods = mods_from_sdl(keymod);
    let key_bit = modifier_bit(chord.key).unwrap_or(0);
    let full_mods = mods == chord.mods || mods == (chord.mods | key_bit);
    if code == chord.key {
        return full_mods;
    }
    if let Some(bit) = modifier_bit(code) {
        let expected = match bit {
            MOD_CTRL if chord.key == Scancode::LCtrl || ((avoid_left & MOD_CTRL != 0) && chord.key != Scancode::RCtrl) => Scancode::RCtrl,
            MOD_CTRL => Scancode::LCtrl,
            MOD_ALT if chord.key == Scancode::LAlt || ((avoid_left & MOD_ALT != 0) && chord.key != Scancode::RAlt) => Scancode::RAlt,
            MOD_ALT => Scancode::LAlt,
            MOD_SHIFT if chord.key == Scancode::LShift || ((avoid_left & MOD_SHIFT != 0) && chord.key != Scancode::RShift) => Scancode::RShift,
            MOD_SHIFT => Scancode::LShift,
            MOD_SUPER if chord.key == Scancode::LGui || ((avoid_left & MOD_SUPER != 0) && chord.key != Scancode::RGui) => Scancode::RGui,
            MOD_SUPER => Scancode::LGui,
            _ => return false,
        };
        return chord.mods & bit != 0 && full_mods && code == expected;
    }
    false
}

pub fn replay_injected_modifier_scancodes(chord: Shortcut) -> Vec<Scancode> {
    replay_injected_modifier_scancodes_avoiding(chord, 0)
}

pub fn replay_injected_modifier_scancodes_avoiding(chord: Shortcut, avoid_left: u8) -> Vec<Scancode> {
    let mut out = Vec::with_capacity(4);
    for (bit, left, right) in [
        (MOD_CTRL, Scancode::LCtrl, Scancode::RCtrl),
        (MOD_ALT, Scancode::LAlt, Scancode::RAlt),
        (MOD_SHIFT, Scancode::LShift, Scancode::RShift),
        (MOD_SUPER, Scancode::LGui, Scancode::RGui),
    ] {
        if chord.mods & bit != 0 {
            let use_right = chord.key == left || ((avoid_left & bit != 0) && chord.key != right);
            out.push(if use_right { right } else { left });
        }
    }
    out
}

pub fn replay_injected_scancodes(chord: Shortcut) -> Vec<Scancode> {
    replay_injected_scancodes_avoiding(chord, 0)
}

pub fn replay_injected_scancodes_avoiding(chord: Shortcut, avoid_left: u8) -> Vec<Scancode> {
    let mut out = replay_injected_modifier_scancodes_avoiding(chord, avoid_left);
    if !out.contains(&chord.key) { out.push(chord.key); }
    out
}

/// Build a local replay chord from a modifier-only tap group (e.g. standalone Super or Super+Shift).
fn modifier_tap_shortcut(taps: &[Scancode]) -> Option<Shortcut> {
    let key = taps.iter().copied()
        .find(|s| modifier_bit(*s) != Some(MOD_SUPER))
        .or_else(|| taps.first().copied())?;
    let key_bit = modifier_bit(key).unwrap_or(0);
    let mut mods = 0;
    for scan in taps {
        if let Some(bit) = modifier_bit(*scan) {
            if bit != key_bit { mods |= bit; }
        }
    }
    Some(Shortcut { mods, key })
}
pub fn parse_shortcut_list(value: &Value) -> (Vec<Shortcut>, usize) {
    parse_shortcut_list_filtered(value, |_| true)
}
pub fn parse_remote_shortcut_list(value: &Value) -> (Vec<Shortcut>, usize) {
    parse_shortcut_list_filtered(value, Shortcut::can_encode_remote)
}
fn parse_shortcut_list_filtered(value: &Value, allow: fn(Shortcut) -> bool) -> (Vec<Shortcut>, usize) {
    let Some(items) = value.as_array() else { return (Vec::new(), usize::from(!value.is_null())); };
    let mut out = Vec::new();
    let mut invalid = 0;
    for item in items {
        match item.as_str().and_then(Shortcut::parse).filter(|s| allow(*s)) {
            Some(shortcut) if !out.contains(&shortcut) => out.push(shortcut),
            Some(_) => {},
            None => invalid += 1,
        }
    }
    (out, invalid)
}
pub fn shortcut_list_json(list: &[Shortcut]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

fn truthy(value: &Value) -> bool {
    value.as_bool().unwrap_or_else(|| value.as_str() == Some("true"))
}

pub fn us_keycode_for_scancode(code: Scancode) -> i32 {
    let s = code as i32;
    match s {
        4..=29 => 'a' as i32 + (s - 4),
        30..=38 => '1' as i32 + (s - 30),
        39 => '0' as i32,
        40 => '\r' as i32,
        41 => 0x1b,
        42 => 0x08,
        43 => '\t' as i32,
        44 => ' ' as i32,
        45 => '-' as i32,
        46 => '=' as i32,
        47 => '[' as i32,
        48 => ']' as i32,
        49 => '\\' as i32,
        50 => '#' as i32,
        51 => ';' as i32,
        52 => '\'' as i32,
        53 => '`' as i32,
        54 => ',' as i32,
        55 => '.' as i32,
        56 => '/' as i32,
        76 => 0x7f,
        _ => s | (1 << 30),
    }
}

pub fn active_keycode_for_scancode(code: Scancode) -> i32 {
    const _: () = assert!(std::mem::size_of::<sdl2::sys::SDL_Scancode>() == std::mem::size_of::<u32>());
    // SAFETY: `Scancode` uses SDL's numeric scancode values; `SDL_GetKeyFromScancode` returns 0 when uninitialized.
    let raw = unsafe { std::mem::transmute::<u32, sdl2::sys::SDL_Scancode>(code as u32) };
    let mapped = unsafe { sdl2::sys::SDL_GetKeyFromScancode(raw) };
    if mapped != 0 { mapped } else { us_keycode_for_scancode(code) }
}

pub fn mapped_modifier_for_scancode(code: Scancode, keymap: fn(Scancode) -> i32) -> Option<Scancode> {
    ShortcutRouter::mapped_modifier_for_keycode(keymap(code))
}

pub fn active_modifier_scancode(code: Scancode) -> Option<Scancode> {
    mapped_modifier_for_scancode(code, active_keycode_for_scancode)
}

fn modifier_from_token(token: &str) -> Option<Scancode> {
    match token.trim().to_ascii_lowercase().as_str() {
        "control_l" | "ctrl_l" | "lctrl" | "lcontrol" => Some(Scancode::LCtrl),
        "control_r" | "ctrl_r" | "rctrl" | "rcontrol" => Some(Scancode::RCtrl),
        "shift_l" | "lshift" => Some(Scancode::LShift),
        "shift_r" | "rshift" => Some(Scancode::RShift),
        "alt_l" | "lalt" => Some(Scancode::LAlt),
        "alt_r" | "ralt" | "altgr" | "iso_level3_shift" | "mode_switch" => Some(Scancode::RAlt),
        "super_l" | "lsuper" | "win_l" | "lwin" | "gui_l" | "lgui" | "meta_l" | "hyper_l" => Some(Scancode::LGui),
        "super_r" | "rsuper" | "win_r" | "rwin" | "gui_r" | "rgui" | "meta_r" | "hyper_r" => Some(Scancode::RGui),
        _ => None,
    }
}

fn xkb_symbol_from_name(name: &str) -> Option<i32> {
    #[cfg(target_os = "linux")]
    {
        let c_name = std::ffi::CString::new(name).ok()?;
        let mut utf32 = 0u32;
        // SAFETY: `c_name` is NUL-terminated and `utf32` is a valid out-pointer.
        let ok = unsafe { uu_viewer_xkb_symbol_from_name(c_name.as_ptr(), &mut utf32) };
        if ok != 0 && (0x20..=(i32::MAX as u32)).contains(&utf32) {
            return Some(utf32 as i32);
        }
    }
    let _ = name;
    None
}

fn xkb_keysyms_for_utf32(utf32: u32) -> (u32, u32) {
    #[cfg(target_os = "linux")]
    {
        let (mut lo, mut hi) = (0u32, 0u32);
        // SAFETY: plain scalar input and valid out-pointers.
        unsafe { uu_viewer_xkb_keysyms_for_utf32(utf32, &mut lo, &mut hi) };
        if lo != 0 { return (lo, hi); }
    }
    if (0x20..=0xff).contains(&utf32) {
        let lo = char::from_u32(utf32).and_then(|c| c.to_lowercase().next()).map_or(utf32, |c| c as u32);
        let hi = char::from_u32(lo).and_then(|c| c.to_uppercase().next()).map_or(lo, |c| c as u32);
        (lo, hi)
    } else if (0x100..=0x10ffff).contains(&utf32) {
        let ks = 0x0100_0000 | utf32;
        (ks, ks)
    } else {
        (0, 0)
    }
}

pub fn replay_keysyms_for_keymap(chord: Shortcut, keymap: fn(Scancode) -> i32) -> (u32, u32) {
    if is_modifier_scancode(chord.key) { return (0, 0); }
    let sym = keymap(chord.key);
    if sym < 0x20 || (sym & (1 << 30)) != 0 || sym == us_keycode_for_scancode(chord.key) {
        return (0, 0);
    }
    xkb_keysyms_for_utf32(sym as u32)
}

pub fn active_replay_keysyms(chord: Shortcut) -> (u32, u32) {
    replay_keysyms_for_keymap(chord, active_keycode_for_scancode)
}

fn xkb_special_scancode(token: &str) -> Option<Scancode> {
    match token.trim().to_ascii_lowercase().as_str() {
        "menu" => Some(Scancode::Application),
        "xf86menukb" => Some(Scancode::Menu),
        "kp_delete" | "kp_separator" => Some(Scancode::KpPeriod),
        "break" => Some(Scancode::Pause),
        "xf86tools" => Some(Scancode::F13),
        "xf86launch5" => Some(Scancode::F14),
        "xf86launch6" => Some(Scancode::F15),
        "xf86launch7" => Some(Scancode::F16),
        "xf86launch8" => Some(Scancode::F17),
        "xf86launch9" => Some(Scancode::F18),
        "xf86audiomicmute" => Some(Scancode::F20),
        _ => None,
    }
}

fn symbol_from_token(token: &str) -> Option<(i32, Option<Scancode>)> {
    if let Some(us_scan) = xkb_special_scancode(token).or_else(|| key_from_token(token)) {
        return Some((us_keycode_for_scancode(us_scan), Some(us_scan)));
    }
    let trimmed = token.trim();
    if trimmed.chars().count() == 1 {
        let ch = trimmed.chars().next()?.to_lowercase().next()?;
        let sym = ch as i32;
        return (sym >= 0x20).then_some((sym, None));
    }
    let builtin = match trimmed.to_ascii_lowercase().as_str() {
        "plus" => Some('+' as i32),
        "numbersign" | "hash" => Some('#' as i32),
        "less" => Some('<' as i32),
        "greater" => Some('>' as i32),
        "ampersand" => Some('&' as i32),
        "parenleft" => Some('(' as i32),
        "parenright" => Some(')' as i32),
        "exclam" => Some('!' as i32),
        "quotedbl" => Some('"' as i32),
        "dollar" => Some('$' as i32),
        "percent" => Some('%' as i32),
        "asterisk" => Some('*' as i32),
        "colon" => Some(':' as i32),
        "question" => Some('?' as i32),
        "at" => Some('@' as i32),
        "asciicircum" | "caret" => Some('^' as i32),
        "underscore" => Some('_' as i32),
        "braceleft" => Some('{' as i32),
        "bar" => Some('|' as i32),
        "braceright" => Some('}' as i32),
        "asciitilde" => Some('~' as i32),
        "odiaeresis" => Some('ö' as i32),
        "adiaeresis" => Some('ä' as i32),
        "udiaeresis" => Some('ü' as i32),
        "ssharp" => Some('ß' as i32),
        "eacute" => Some('é' as i32),
        "egrave" => Some('è' as i32),
        "ecircumflex" => Some('ê' as i32),
        "agrave" => Some('à' as i32),
        "ugrave" => Some('ù' as i32),
        "ccedilla" => Some('ç' as i32),
        "ntilde" => Some('ñ' as i32),
        "aring" => Some('å' as i32),
        "ae" => Some('æ' as i32),
        "oslash" => Some('ø' as i32),
        _ => None,
    };
    builtin.or_else(|| xkb_symbol_from_name(trimmed)).map(|sym| (sym, None))
}

fn evdev_to_scancode(evdev: u16) -> Option<Scancode> {
    match evdev {
        29 => return Some(Scancode::LCtrl),
        42 => return Some(Scancode::LShift),
        56 => return Some(Scancode::LAlt),
        125 => return Some(Scancode::LGui),
        97 => return Some(Scancode::RCtrl),
        54 => return Some(Scancode::RShift),
        100 => return Some(Scancode::RAlt),
        126 => return Some(Scancode::RGui),
        _ => {}
    }
    KEYS.iter().find_map(|(_, code)| (scancode_to_evdev(*code) == Some(evdev)).then_some(*code))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BindTrigger {
    CatchAll,
    Physical(Scancode),
    Symbol { sym: i32, us_scan: Option<Scancode> },
    ModifierSymbol(Scancode),
    ModifierPhysical(Scancode),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LocalBind {
    pub mods: u8,
    pub trigger: BindTrigger,
    pub release: bool,
    pub repeat: bool,
    pub submap: String,
    pub universal: bool,
    pub target_submap: Option<String>,
}

pub fn normalize_hyprland_submap(name: &str) -> String {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed == "default" || trimmed == "reset" {
        String::new()
    } else {
        trimmed.to_owned()
    }
}

/// Parse `hyprctl binds -j` without logging keys, preserving per-submap, symbol, keycode, and modifier binds.
pub fn parse_hyprland_binds(value: &Value) -> Vec<LocalBind> {
    let Some(items) = value.as_array() else { return Vec::new(); };
    let mut out: Vec<LocalBind> = Vec::new();
    for item in items {
        if truthy(&item["mouse"]) { continue; }
        let submap = normalize_hyprland_submap(item["submap"].as_str().unwrap_or(""));
        let universal = truthy(&item["submap_universal"]);
        let release = truthy(&item["release"]);
        let repeat = truthy(&item["repeat"]);
        let catch_all = truthy(&item["catch_all"]);
        let target_submap = item["dispatcher"].as_str()
            .filter(|d| d.trim().eq_ignore_ascii_case("submap"))
            .map(|_| normalize_hyprland_submap(item["arg"].as_str().unwrap_or("")));
        let (mods, trigger) = if catch_all {
            (0, BindTrigger::CatchAll)
        } else {
            let mask = item["modmask"].as_u64().unwrap_or(0);
            if mask & !((1 << 0) | (1 << 2) | (1 << 3) | (1 << 6)) != 0 { continue; }
            let mut mods = 0u8;
            if mask & (1 << 0) != 0 { mods |= MOD_SHIFT; }
            if mask & (1 << 2) != 0 { mods |= MOD_CTRL; }
            if mask & (1 << 3) != 0 { mods |= MOD_ALT; }
            if mask & (1 << 6) != 0 { mods |= MOD_SUPER; }
            let from_key = item["key"].as_str().map(str::trim).filter(|k| !k.is_empty()).and_then(|k| {
                if let Some(code_num) = k.strip_prefix("code:").and_then(|n| n.parse::<u64>().ok()) {
                    let evdev = code_num.checked_sub(8)?;
                    let scan = evdev_to_scancode(evdev as u16)?;
                    Some(if is_modifier_scancode(scan) { BindTrigger::ModifierPhysical(scan) } else { BindTrigger::Physical(scan) })
                } else if let Some(mod_scan) = modifier_from_token(k) {
                    Some(BindTrigger::ModifierSymbol(mod_scan))
                } else {
                    symbol_from_token(k).map(|(sym, us_scan)| BindTrigger::Symbol { sym, us_scan })
                }
            });
            let trigger = from_key.or_else(|| {
                let keycode = item["keycode"].as_u64()?;
                let evdev = keycode.checked_sub(8)?;
                let scan = evdev_to_scancode(evdev as u16)?;
                Some(if is_modifier_scancode(scan) { BindTrigger::ModifierPhysical(scan) } else { BindTrigger::Physical(scan) })
            });
            let Some(trigger) = trigger else { continue; };
            (mods, trigger)
        };
        if let Some(existing) = out.iter_mut().find(|b| {
            b.mods == mods && b.trigger == trigger && b.release == release && b.submap == submap && b.universal == universal
        }) {
            existing.repeat |= repeat;
            if target_submap.is_some() { existing.target_submap = target_submap; }
        } else {
            out.push(LocalBind { mods, trigger, release, repeat, submap, universal, target_submap });
        }
    }
    out
}

/// Default/universal non-modifier shortcuts from `hyprctl binds -j` (US reference positions).
pub fn hyprland_binds_from_json(value: &Value) -> Vec<Shortcut> {
    let mut out = Vec::new();
    for bind in parse_hyprland_binds(value) {
        if bind.submap.is_empty() || bind.universal {
            let key = match bind.trigger {
                BindTrigger::Physical(scan) => Some(scan),
                BindTrigger::Symbol { us_scan: Some(scan), .. } => Some(scan),
                _ => None,
            };
            if let Some(key) = key {
                let shortcut = Shortcut { mods: bind.mods, key };
                if !out.contains(&shortcut) { out.push(shortcut); }
            }
        }
    }
    out
}

#[cfg(unix)]
pub fn query_hyprland_submap_socket(path: &std::path::Path) -> Option<String> {
    use std::io::{Read, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(path).ok()?;
    let timeout = Some(Duration::from_millis(20));
    let _ = stream.set_read_timeout(timeout);
    let _ = stream.set_write_timeout(timeout);
    stream.write_all(b"submap").ok()?;
    let mut reply = String::new();
    stream.take(256).read_to_string(&mut reply).ok()?;
    Some(normalize_hyprland_submap(&reply))
}

#[cfg(unix)]
fn hyprland_socket_path() -> Option<std::path::PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let instance = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").filter(|s| !s.is_empty())?;
    Some(std::path::PathBuf::from(runtime).join("hypr").join(instance).join(".socket.sock"))
}

pub fn query_hyprland_submap_fast() -> Option<String> {
    #[cfg(unix)]
    {
        let path = hyprland_socket_path()?;
        query_hyprland_submap_socket(&path)
    }
    #[cfg(not(unix))]
    { None }
}

pub fn query_hyprland_submap() -> Option<String> {
    if let Some(submap) = query_hyprland_submap_fast() {
        return Some(submap);
    }
    let output = std::process::Command::new("hyprctl").arg("submap").output().ok()?;
    if !output.status.success() { return None; }
    let reply = std::str::from_utf8(&output.stdout).ok()?;
    Some(normalize_hyprland_submap(reply))
}

pub fn load_hyprland_binds() -> Vec<LocalBind> {
    let Ok(output) = std::process::Command::new("hyprctl").args(["binds", "-j"]).output() else {
        return Vec::new();
    };
    if !output.status.success() { return Vec::new(); }
    let Ok(value) = serde_json::from_slice::<Value>(&output.stdout) else { return Vec::new(); };
    let binds = parse_hyprland_binds(&value);
    log::info!("Local compositor shortcut bindings loaded: count={}", binds.len());
    binds
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReplayOp {
    Tap(Shortcut),
    Hold(Shortcut),
    Release { held: Shortcut, chord: Shortcut },
}

impl ReplayOp {
    pub fn chord(self) -> Shortcut {
        match self {
            Self::Tap(c) | Self::Hold(c) => c,
            Self::Release { chord, .. } => chord,
        }
    }
    pub fn held_chord(self) -> Option<Shortcut> {
        match self {
            Self::Hold(held) | Self::Release { held, .. } => Some(held),
            Self::Tap(_) => None,
        }
    }
}

#[cfg(target_os = "linux")]
extern "C" {
    fn uu_viewer_keyboard_replay(mods: u32, key: u32, avoid_left: u32, keysym_lo: u32, keysym_hi: u32) -> i32;
    fn uu_viewer_keyboard_hold(mods: u32, key: u32, avoid_left: u32, keysym_lo: u32, keysym_hi: u32) -> i32;
    fn uu_viewer_keyboard_release(key: u32) -> i32;
    fn uu_viewer_keyboard_release_all();
    fn uu_viewer_xkb_symbol_from_name(name: *const libc::c_char, out_utf32: *mut u32) -> i32;
    fn uu_viewer_xkb_keysyms_for_utf32(utf32: u32, out_lo: *mut u32, out_hi: *mut u32);
}
pub fn execute_replay_op(op: ReplayOp, keysyms: (u32, u32)) -> bool {
    execute_replay_op_avoiding(op, 0, keysyms)
}
pub fn execute_replay_op_avoiding(op: ReplayOp, avoid_left: u8, keysyms: (u32, u32)) -> bool {
    let chord = op.chord();
    let Some(key) = chord.evdev_key() else {
        if let ReplayOp::Release { held, .. } = op {
            release_local_hold(held);
        }
        return false;
    };
    #[cfg(target_os = "linux")]
    {
        let avoid = xkb_modmask_from_bits(avoid_left);
        // SAFETY: the C helpers read plain scalar values and dynamically load Wayland.
        unsafe {
            match op {
                ReplayOp::Tap(_) => uu_viewer_keyboard_replay(chord.xkb_modmask(), key, avoid, keysym_lo_hi(keysyms).0, keysym_lo_hi(keysyms).1) != 0,
                ReplayOp::Hold(_) => uu_viewer_keyboard_hold(chord.xkb_modmask(), key, avoid, keysym_lo_hi(keysyms).0, keysym_lo_hi(keysyms).1) != 0,
                ReplayOp::Release { held, chord } => {
                    let Some(held_key) = held.evdev_key() else { return false; };
                    let released = uu_viewer_keyboard_release(held_key) != 0;
                    if held == chord {
                        released
                    } else {
                        let tapped = uu_viewer_keyboard_replay(chord.xkb_modmask(), key, avoid, keysym_lo_hi(keysyms).0, keysym_lo_hi(keysyms).1) != 0;
                        released && tapped
                    }
                }
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (avoid_left, key, keysyms);
        false
    }
}
#[cfg(target_os = "linux")]
fn keysym_lo_hi(keysyms: (u32, u32)) -> (u32, u32) { keysyms }
pub fn release_local_hold(shortcut: Shortcut) {
    #[cfg(target_os = "linux")]
    if let Some(key) = shortcut.evdev_key() {
        unsafe { let _ = uu_viewer_keyboard_release(key); }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = shortcut;
}
pub fn release_all_local_holds() {
    #[cfg(target_os = "linux")]
    unsafe { uu_viewer_keyboard_release_all(); }
}
pub fn replay_local_with_keysyms(shortcut: Shortcut, keysyms: (u32, u32)) -> bool {
    execute_replay_op(ReplayOp::Tap(shortcut), keysyms)
}
pub fn replay_local(shortcut: Shortcut) -> bool {
    replay_local_with_keysyms(shortcut, active_replay_keysyms(shortcut))
}

const MOD_WAIT: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, PartialEq, Eq)]
struct ModRef {
    phys: Option<Scancode>,
    eff: Scancode,
}

#[derive(Clone, Copy)]
struct HeldMod {
    phys: Option<Scancode>,
    eff: Scancode,
    forward: bool,
    used: bool,
    since: Instant,
    seq: u64,
}

impl HeldMod {
    fn mod_ref(self) -> ModRef { ModRef { phys: self.phys, eff: self.eff } }
}

#[derive(Clone, Copy)]
struct TapMod {
    phys: Option<Scancode>,
    eff: Scancode,
    since: Instant,
    seq: u64,
    up_seq: u64,
}

impl TapMod {
    fn mod_ref(self) -> ModRef { ModRef { phys: self.phys, eff: self.eff } }
}

#[derive(Clone)]
struct PendingReleaseKey {
    scan: Scancode,
    mods: u8,
    held_vk: bool,
    op: ReplayOp,
    origin_submap: String,
    universal: bool,
    target_submap: Option<String>,
}

impl PendingReleaseKey {
    fn release_hold(&self) {
        if self.held_vk {
            if let Some(held) = self.op.held_chord() {
                release_local_hold(held);
            }
        }
    }
}

/// Keyboard chord router used while a shortcuts inhibitor is active.
pub struct ShortcutRouter {
    held: Vec<HeldMod>,
    tap_mods: Vec<TapMod>,
    released_context_mods: Vec<ModRef>,
    remote_held: Vec<Scancode>,
    pending_release: Vec<PendingReleaseKey>,
    local_menu_mods: Vec<u8>,
    remote_whitelist: Vec<Shortcut>,
    input_generation: u64,
    next_seq: u64,
    pub local_binds: Vec<LocalBind>,
    pub active_submap: String,
    pub binds_loaded: bool,
    hyprland_live: bool,
    suppress_remote: bool,
    keymap: fn(Scancode) -> i32,
}

impl ShortcutRouter {
    pub fn new() -> Self {
        Self { held: Vec::new(), tap_mods: Vec::new(), released_context_mods: Vec::new(),
            remote_held: Vec::new(), pending_release: Vec::new(), local_menu_mods: Vec::new(),
            remote_whitelist: Vec::new(),
            input_generation: 0, next_seq: 0, local_binds: Vec::new(), active_submap: String::new(),
            binds_loaded: false, hyprland_live: false, suppress_remote: false,
            keymap: active_keycode_for_scancode }
    }
    fn alloc_seq(&mut self) -> u64 {
        self.next_seq = self.next_seq.wrapping_add(1);
        self.next_seq
    }
    pub fn set_keymap(&mut self, keymap: fn(Scancode) -> i32) {
        self.keymap = keymap;
    }
    pub fn keymap(&self) -> fn(Scancode) -> i32 {
        self.keymap
    }
    pub fn set_suppress_remote(&mut self, suppress: bool) {
        self.suppress_remote = suppress;
    }
    pub fn reset(&mut self) {
        let had_held_vk = self.pending_release.iter().any(|p| p.held_vk);
        self.held.clear(); self.tap_mods.clear(); self.released_context_mods.clear();
        self.remote_held.clear(); self.pending_release.clear(); self.local_menu_mods.clear();
        self.remote_whitelist.clear();
        if had_held_vk { release_all_local_holds(); }
    }
    pub fn cancel_held_release(&mut self, held: Shortcut) {
        self.pending_release.retain(|p| !(p.held_vk && p.op.held_chord() == Some(held)));
    }
    fn push_held_release(&mut self, scan: Scancode, mods: u8, held: Shortcut, chord: Shortcut,
                         origin_submap: String, universal: bool, target_submap: Option<String>) {
        let held_evdev = held.evdev_key();
        self.pending_release.retain(|p| {
            !(p.held_vk && held_evdev.is_some() && p.op.held_chord().and_then(Shortcut::evdev_key) == held_evdev)
        });
        self.pending_release.push(PendingReleaseKey {
            scan, mods, held_vk: true,
            op: ReplayOp::Release { held, chord },
            origin_submap,
            universal,
            target_submap,
        });
    }
    fn press_mod(m: ModRef, input: &mut super::input::Input) -> Option<Value> {
        match m.phys {
            Some(phys) => input.key_mapped(phys as i32, m.eff as i32, true),
            None => input.press_synthetic_modifier(m.eff as i32),
        }
    }
    fn release_mod(m: ModRef, held: &[HeldMod], remote_held: &[Scancode],
                   input: &mut super::input::Input) -> Option<Value> {
        match m.phys {
            Some(phys) => input.release_modifier_physical(phys as i32),
            None => {
                let (removed, msg) = input.release_synthetic_modifier(m.eff as i32);
                if removed {
                    msg
                } else if !remote_held.contains(&m.eff)
                    && !held.iter().any(|h| h.forward && h.phys == Some(m.eff))
                {
                    input.release_modifier_physical(m.eff as i32)
                } else {
                    None
                }
            }
        }
    }
    fn reconcile_input(&mut self, input: &super::input::Input) {
        let generation = input.generation();
        if generation != self.input_generation {
            self.input_generation = generation;
            for held in &mut self.held { held.forward = false; }
            self.tap_mods.clear();
            self.released_context_mods.clear();
            self.remote_held.clear();
        }
    }
    pub fn ensure_local_binds(&mut self) {
        if !self.binds_loaded {
            self.local_binds = load_hyprland_binds();
            self.hyprland_live = !self.local_binds.is_empty();
            if self.hyprland_live {
                if let Some(submap) = query_hyprland_submap() { self.active_submap = submap; }
            }
            self.binds_loaded = true;
        } else {
            self.refresh_active_submap_fast();
        }
    }
    pub fn tracks_hyprland_submap(&self) -> bool {
        self.hyprland_live
    }
    pub fn set_active_submap(&mut self, submap: String) {
        self.active_submap = normalize_hyprland_submap(&submap);
    }
    pub fn refresh_active_submap_fast(&mut self) {
        if self.hyprland_live {
            if let Some(submap) = query_hyprland_submap_fast() { self.active_submap = submap; }
        }
    }
    pub fn replay_keysyms(&self, chord: Shortcut) -> (u32, u32) {
        replay_keysyms_for_keymap(chord, self.keymap)
    }
    fn bind_is_active_in(submap: &str, bind: &LocalBind) -> bool {
        bind.universal || bind.submap == submap
    }
    fn bind_is_active(&self, bind: &LocalBind) -> bool {
        Self::bind_is_active_in(&self.active_submap, bind)
    }
    fn bind_matches_chord_in(&self, submap: &str, bind: &LocalBind, chord: Shortcut) -> Option<Shortcut> {
        if !Self::bind_is_active_in(submap, bind) { return None; }
        match bind.trigger {
            BindTrigger::CatchAll => Some(chord),
            BindTrigger::Physical(scan) | BindTrigger::ModifierPhysical(scan)
                if bind.mods == chord.mods && scan == chord.key => Some(chord),
            BindTrigger::Symbol { sym, us_scan }
                if bind.mods == chord.mods && (self.keymap)(chord.key) == sym =>
            {
                let key = if sym < 0x20 || (sym & (1 << 30)) != 0 || is_modifier_scancode(chord.key) {
                    us_scan.unwrap_or(chord.key)
                } else {
                    chord.key
                };
                Some(Shortcut { mods: chord.mods, key })
            }
            _ => None,
        }
    }
    fn resolve_exact_local_bind_in(&self, submap: &str, chord: Shortcut, release: bool)
        -> Option<(Shortcut, Option<String>, bool)>
    {
        let mut matched: Option<(Shortcut, Option<String>, bool)> = None;
        for b in &self.local_binds {
            if b.release != release || matches!(b.trigger, BindTrigger::CatchAll) { continue; }
            if let Some(replay_chord) = self.bind_matches_chord_in(submap, b, chord) {
                if let Some(prev) = &mut matched {
                    prev.2 |= b.repeat;
                    if prev.1.is_none() && b.target_submap.is_some() {
                        prev.1 = b.target_submap.clone();
                    }
                } else {
                    matched = Some((replay_chord, b.target_submap.clone(), b.repeat));
                }
            }
        }
        matched
    }
    fn resolve_exact_local_bind(&self, chord: Shortcut, release: bool)
        -> Option<(Shortcut, Option<String>, bool)>
    {
        self.resolve_exact_local_bind_in(&self.active_submap, chord, release)
    }
    fn resolve_catchall_local_bind_in(&self, submap: &str, chord: Shortcut, release: bool)
        -> Option<(Shortcut, Option<String>, bool)>
    {
        self.local_binds.iter().find_map(|b| {
            (b.release == release && matches!(b.trigger, BindTrigger::CatchAll))
                .then(|| self.bind_matches_chord_in(submap, b, chord).map(|c| (c, b.target_submap.clone(), b.repeat)))
                .flatten()
        })
    }
    fn resolve_catchall_local_bind(&self, chord: Shortcut, release: bool)
        -> Option<(Shortcut, Option<String>, bool)>
    {
        self.resolve_catchall_local_bind_in(&self.active_submap, chord, release)
    }
    fn resolve_press_local_bind_in(&self, submap: &str, chord: Shortcut)
        -> Option<(Shortcut, Option<String>, bool)>
    {
        self.resolve_exact_local_bind_in(submap, chord, false)
            .or_else(|| self.resolve_exact_local_bind_in(submap, chord, true).is_none()
                .then(|| self.resolve_catchall_local_bind_in(submap, chord, false)).flatten())
    }
    fn resolve_release_local_bind_in(&self, submap: &str, chord: Shortcut)
        -> Option<(Shortcut, Option<String>, bool)>
    {
        self.resolve_exact_local_bind_in(submap, chord, true)
            .or_else(|| self.resolve_catchall_local_bind_in(submap, chord, true))
    }
    fn release_bind_is_universal_in(&self, submap: &str, chord: Shortcut) -> bool {
        let has_exact = self.local_binds.iter().any(|b| {
            b.release && !matches!(b.trigger, BindTrigger::CatchAll)
                && self.bind_matches_chord_in(submap, b, chord).is_some()
        });
        self.local_binds.iter().any(|b| {
            b.release && b.universal
                && (!has_exact || !matches!(b.trigger, BindTrigger::CatchAll))
                && self.bind_matches_chord_in(submap, b, chord).is_some()
        })
    }
    fn modifier_release_bind_is_universal_in(&self, submap: &str, m: ModRef, total_mods: u8, pair: bool) -> bool {
        self.local_binds.iter().any(|b| {
            b.universal && self.modifier_bind_match(submap, b, true, m, total_mods, pair).is_some()
        })
    }
    fn resolve_local_bind(&self, chord: Shortcut) -> Option<(Shortcut, Option<String>)> {
        self.resolve_exact_local_bind(chord, false)
            .or_else(|| self.resolve_exact_local_bind(chord, true))
            .or_else(|| self.resolve_catchall_local_bind(chord, false))
            .or_else(|| self.resolve_catchall_local_bind(chord, true))
            .map(|(c, target, _)| (c, target))
    }
    pub fn matches_local_bind(&self, chord: Shortcut) -> bool {
        self.resolve_local_bind(chord).is_some()
    }
    fn mapped_modifier_for_keycode(sym: i32) -> Option<Scancode> {
        for scan in [
            Scancode::LCtrl, Scancode::RCtrl,
            Scancode::LAlt, Scancode::RAlt,
            Scancode::LShift, Scancode::RShift,
            Scancode::LGui, Scancode::RGui,
        ] {
            if sym == us_keycode_for_scancode(scan) {
                return Some(scan);
            }
        }
        None
    }
    fn effective_modifier_scancode(&self, code: Scancode) -> Option<Scancode> {
        Self::mapped_modifier_for_keycode((self.keymap)(code))
    }
    fn held_mod_bits(&self) -> u8 {
        let mut bits = 0;
        for h in &self.held { bits |= modifier_bit(h.eff).unwrap_or(0); }
        bits
    }
    fn modifier_bind_match(&self, submap: &str, bind: &LocalBind, release: bool,
                           m: ModRef, total_mods: u8, pair_held: bool)
        -> Option<(Shortcut, Option<String>)>
    {
        if !Self::bind_is_active_in(submap, bind) || bind.release != release { return None; }
        let self_bit = modifier_bit(m.eff)?;
        let replay_scan = match bind.trigger {
            BindTrigger::ModifierSymbol(target_mod) if target_mod == m.eff => target_mod,
            BindTrigger::ModifierPhysical(phys_scan) if m.phys == Some(phys_scan) => phys_scan,
            BindTrigger::Physical(phys_scan) if m.phys == Some(phys_scan) => phys_scan,
            _ => return None,
        };
        if (bind.mods | self_bit) != total_mods { return None; }
        if !release && bind.mods == self_bit && !pair_held { return None; }
        let keep_self_mod = pair_held && (bind.mods & self_bit != 0);
        let mods = if keep_self_mod { bind.mods | self_bit } else { bind.mods & !self_bit };
        Some((Shortcut { mods, key: replay_scan }, bind.target_submap.clone()))
    }
    fn find_modifier_press_bind(&self, m: ModRef, total_mods: u8, pair_held: bool)
        -> Option<(Shortcut, Option<String>)>
    {
        self.local_binds.iter().find_map(|b| {
            self.modifier_bind_match(&self.active_submap, b, false, m, total_mods, pair_held)
        })
    }
    fn find_modifier_release_bind_in(&self, submap: &str, m: ModRef, total_mods: u8, pair: bool)
        -> Option<(Shortcut, Option<String>)>
    {
        self.local_binds.iter().find_map(|b| {
            self.modifier_bind_match(submap, b, true, m, total_mods, pair)
        })
    }
    fn find_modifier_release_bind(&self, m: ModRef, group: &[ModRef])
        -> Option<(Shortcut, Option<String>)>
    {
        let mut total_mods = 0u8;
        for g in group { total_mods |= modifier_bit(g.eff).unwrap_or(0); }
        let self_bit = modifier_bit(m.eff)?;
        let pair = group.iter().filter(|g| modifier_bit(g.eff) == Some(self_bit)).count() > 1;
        if self.find_modifier_press_bind(m, total_mods, pair).is_some() { return None; }
        self.find_modifier_release_bind_in(&self.active_submap, m, total_mods, pair)
    }
    fn find_modifier_group_bind(&self, group: &[ModRef], unused_triggers: &[ModRef])
        -> Option<(Shortcut, Option<String>)>
    {
        let mut total_mods = 0u8;
        for g in group { total_mods |= modifier_bit(g.eff).unwrap_or(0); }
        self.local_binds.iter().find_map(|b| {
            for &cand in unused_triggers {
                if !group.contains(&cand) { continue; }
                let Some(self_bit) = modifier_bit(cand.eff) else { continue; };
                let pair = group.iter().filter(|g| modifier_bit(g.eff) == Some(self_bit)).count() > 1;
                if self.find_modifier_press_bind(cand, total_mods, pair).is_some() { continue; }
                if let Some(matched) = self.modifier_bind_match(&self.active_submap, b, true, cand, total_mods, pair) {
                    return Some(matched);
                }
            }
            None
        })
    }
    fn has_pending_local_modifier_bind(&self) -> bool {
        let mut unused: Vec<ModRef> = self.held.iter().filter(|h| !h.used).map(|h| h.mod_ref()).collect();
        for t in &self.tap_mods {
            let r = t.mod_ref();
            if !unused.contains(&r) { unused.push(r); }
        }
        if unused.is_empty() { return false; }
        let mut group = unused.clone();
        for h in &self.held {
            let r = h.mod_ref();
            if !group.contains(&r) { group.push(r); }
        }
        for &r in &self.released_context_mods {
            if !group.contains(&r) { group.push(r); }
        }
        self.find_modifier_group_bind(&group, &unused).is_some()
    }
    fn mark_used(&mut self) {
        for held in &mut self.held { held.used = true; }
        self.tap_mods.clear();
        self.released_context_mods.clear();
    }
    /// Reconcile physical modifier state from the event snapshot; handles modifiers held before
    /// focus or across chords whose keydown was consumed by the viewer UI.
    fn sync_modifiers(&mut self, keymod: Mod, input: &mut super::input::Input, out: &mut Vec<Value>) {
        self.sync_modifiers_ignoring(keymod, Mod::NOMOD, input, out);
    }
    fn sync_modifiers_ignoring(&mut self, keymod: Mod, ignore_flag: Mod,
                               input: &mut super::input::Input, out: &mut Vec<Value>) {
        let flags = [
            (Scancode::LCtrl, Mod::LCTRLMOD), (Scancode::RCtrl, Mod::RCTRLMOD),
            (Scancode::LAlt, Mod::LALTMOD), (Scancode::RAlt, Mod::RALTMOD),
            (Scancode::LShift, Mod::LSHIFTMOD), (Scancode::RShift, Mod::RSHIFTMOD),
            (Scancode::LGui, Mod::LGUIMOD), (Scancode::RGui, Mod::RGUIMOD),
        ];
        for (mod_scan, flag) in flags {
            if flag == ignore_flag { continue; }
            let want = keymod.intersects(flag);
            let has_any = self.held.iter().any(|h| h.eff == mod_scan);
            if want {
                if !has_any {
                    let seq = self.alloc_seq();
                    self.held.push(HeldMod {
                        phys: None,
                        eff: mod_scan,
                        forward: input.modifier_held(mod_scan as i32),
                        used: true,
                        since: Instant::now(),
                        seq,
                    });
                }
            } else {
                let mut i = 0;
                while i < self.held.len() {
                    if self.held[i].eff == mod_scan {
                        let held = self.held.remove(i);
                        if held.forward && !self.held.iter().any(|h| h.forward && h.mod_ref() == held.mod_ref()) {
                            if let Some(m) = Self::release_mod(held.mod_ref(), &self.held, &self.remote_held, input) { out.push(m); }
                        }
                    } else {
                        i += 1;
                    }
                }
            }
        }
        if self.held.is_empty() {
            self.tap_mods.clear();
            self.released_context_mods.clear();
        }
    }
    fn seed_present_modifiers(&mut self, keymod: Mod, input: &super::input::Input) {
        let phys = keymod & phys_mod_mask();
        if phys.is_empty() { return; }
        for (mod_scan, flag) in [
            (Scancode::LCtrl, Mod::LCTRLMOD), (Scancode::RCtrl, Mod::RCTRLMOD),
            (Scancode::LAlt, Mod::LALTMOD), (Scancode::RAlt, Mod::RALTMOD),
            (Scancode::LShift, Mod::LSHIFTMOD), (Scancode::RShift, Mod::RSHIFTMOD),
            (Scancode::LGui, Mod::LGUIMOD), (Scancode::RGui, Mod::RGUIMOD),
        ] {
            if phys.intersects(flag) && !self.held.iter().any(|h| h.eff == mod_scan) {
                let seq = self.alloc_seq();
                self.held.push(HeldMod {
                    phys: None,
                    eff: mod_scan,
                    forward: input.modifier_held(mod_scan as i32),
                    used: true,
                    since: Instant::now(),
                    seq,
                });
            }
        }
    }
    pub fn sync_physical_modifiers(&mut self, keymod: Mod, input: &mut super::input::Input,
                                   out: &mut Vec<Value>) {
        self.reconcile_input(input);
        self.sync_modifiers(keymod, input, out);
    }
    pub fn activate_from_physical_state(&mut self, phys_keys: &[Scancode], keymod: Mod,
                                        input: &mut super::input::Input, out: &mut Vec<Value>) {
        self.reconcile_input(input);
        for &phys in phys_keys {
            if let Some(eff) = self.effective_modifier_scancode(phys) {
                if input.modifier_held(eff as i32) {
                    let _ = input.press_nonrouted_modifier(phys as i32, eff as i32);
                }
                if !self.held.iter().any(|h| h.phys == Some(phys)) {
                    let seq = self.alloc_seq();
                    self.held.push(HeldMod {
                        phys: Some(phys),
                        eff,
                        forward: input.physical_held(phys as i32),
                        used: true,
                        since: Instant::now(),
                        seq,
                    });
                }
            } else if input.physical_held(phys as i32) && !self.remote_held.contains(&phys) {
                self.remote_held.push(phys);
            }
        }
        input.normalize_modifiers_for_router(|p| phys_keys.iter().any(|&k| k as i32 == p));
        self.sync_modifiers(keymod, input, out);
    }
    fn emit_remote_taps(&self, taps: &[TapMod], remote_first: bool, super_active: bool,
                        input: &mut super::input::Input, out: &mut Vec<Value>) {
        if self.suppress_remote || taps.is_empty() { return; }
        if !remote_first && (super_active || self.held.iter().any(|h| modifier_bit(h.eff) == Some(MOD_SUPER))) {
            return;
        }
        let mut steps: Vec<(u64, bool, usize)> = Vec::with_capacity(taps.len() * 2);
        for (idx, t) in taps.iter().enumerate() {
            if !remote_first && modifier_bit(t.eff) == Some(MOD_SUPER) { continue; }
            steps.push((t.seq, true, idx));
            steps.push((t.up_seq, false, idx));
        }
        steps.sort_by_key(|&(seq, down, _)| (seq, !down));
        let mut pressed = vec![false; taps.len()];
        for (_, down, idx) in steps {
            let m = taps[idx].mod_ref();
            if down {
                if self.held.iter().any(|h| h.eff == m.eff && h.forward) { continue; }
                if let Some(message) = Self::press_mod(m, input) { out.push(message); }
                pressed[idx] = true;
            } else if pressed[idx] {
                pressed[idx] = false;
                if let Some(message) = Self::release_mod(m, &self.held, &self.remote_held, input) { out.push(message); }
            }
        }
    }
    fn flush_modifiers(&mut self, input: &mut super::input::Input, out: &mut Vec<Value>,
                       remote_first: bool, only_unused: bool, skip_mods: u8, mark_used: bool) {
        self.released_context_mods.clear();
        let mut raw_taps = std::mem::take(&mut self.tap_mods);
        let had_taps = !raw_taps.is_empty();
        if self.suppress_remote {
            if mark_used || had_taps {
                for held in &mut self.held {
                    if only_unused && held.used { continue; }
                    if modifier_bit(held.eff).is_some_and(|b| skip_mods & b != 0) { continue; }
                    held.used = true;
                }
            }
            return;
        }
        raw_taps.sort_by_key(|t| t.seq);
        let block_taps = !remote_first && self.held.iter().any(|h| modifier_bit(h.eff) == Some(MOD_SUPER));
        let taps: Vec<TapMod> = if block_taps {
            Vec::new()
        } else {
            raw_taps.into_iter()
                .filter(|t| remote_first || modifier_bit(t.eff) != Some(MOD_SUPER))
                .collect()
        };
        #[derive(Clone, Copy)]
        enum FlushStep { TapPress(usize), TapRelease(usize), HeldPress(usize) }
        let mut steps: Vec<(u64, u8, FlushStep)> = Vec::with_capacity(taps.len() * 2 + self.held.len());
        for (idx, t) in taps.iter().enumerate() {
            steps.push((t.seq, 1, FlushStep::TapPress(idx)));
            steps.push((t.up_seq, 0, FlushStep::TapRelease(idx)));
        }
        for (idx, h) in self.held.iter_mut().enumerate() {
            if h.forward {
                if mark_used || had_taps { h.used = true; }
                continue;
            }
            if (only_unused && h.used) || modifier_bit(h.eff).is_some_and(|b| skip_mods & b != 0) {
                continue;
            }
            steps.push((h.seq, 1, FlushStep::HeldPress(idx)));
        }
        steps.sort_by_key(|&(seq, ord, _)| (seq, ord));
        let mut pressed = vec![false; taps.len()];
        for (_, _, step) in steps {
            match step {
                FlushStep::TapPress(idx) => {
                    let m = taps[idx].mod_ref();
                    if self.held.iter().any(|h| h.eff == m.eff && h.forward) { continue; }
                    if let Some(msg) = Self::press_mod(m, input) { out.push(msg); }
                    pressed[idx] = true;
                }
                FlushStep::TapRelease(idx) => {
                    if pressed[idx] {
                        pressed[idx] = false;
                        let m = taps[idx].mod_ref();
                        if let Some(msg) = Self::release_mod(m, &self.held, &self.remote_held, input) { out.push(msg); }
                    }
                }
                FlushStep::HeldPress(idx) => {
                    let m = self.held[idx].mod_ref();
                    if let Some(msg) = Self::press_mod(m, input) { out.push(msg); }
                    self.held[idx].forward = true;
                    if mark_used || had_taps { self.held[idx].used = true; }
                }
            }
        }
    }
    fn pending_blacklisted_menu_mods(&self) -> u8 {
        if !self.tap_mods.is_empty() || self.local_menu_mods.is_empty() { return 0; }
        let held_bits = self.held_mod_bits();
        let menu_bits = held_bits & (MOD_SUPER | MOD_ALT);
        if menu_bits != 0 && self.local_menu_mods.iter().any(|&m| (m & held_bits) == held_bits) {
            held_bits
        } else {
            0
        }
    }
    pub fn flush_expired(&mut self, input: &mut super::input::Input, out: &mut Vec<Value>, remote_first: bool) {
        if self.suppress_remote { return; }
        self.reconcile_input(input);
        if !remote_first && (self.held.iter().any(|h| modifier_bit(h.eff) == Some(MOD_SUPER))
            || self.tap_mods.iter().any(|t| modifier_bit(t.eff) == Some(MOD_SUPER))
            || self.has_pending_local_modifier_bind()) {
            return;
        }
        let now = Instant::now();
        let skip_mods = if remote_first { self.pending_blacklisted_menu_mods() } else { MOD_SUPER };
        let mut has_pending = false;
        let all_held_expired = self.held.iter()
            .filter(|h| !h.forward && !h.used && !modifier_bit(h.eff).is_some_and(|b| skip_mods & b != 0))
            .all(|h| { has_pending = true; now.duration_since(h.since) >= MOD_WAIT });
        let all_taps_expired = self.tap_mods.iter()
            .filter(|t| !modifier_bit(t.eff).is_some_and(|b| skip_mods & b != 0))
            .all(|t| { has_pending = true; now.duration_since(t.since) >= MOD_WAIT });
        if has_pending && all_held_expired && all_taps_expired {
            self.flush_modifiers(input, out, remote_first, true, skip_mods, false);
        }
    }
    pub fn needs_pointer_flush(&self, input: &super::input::Input, remote_first: bool) -> bool {
        if self.suppress_remote { return false; }
        if input.generation() != self.input_generation && (!self.held.is_empty() || !self.tap_mods.is_empty()) {
            return true;
        }
        let skip_super = !remote_first;
        self.held.iter().any(|h| !h.forward && !(skip_super && modifier_bit(h.eff) == Some(MOD_SUPER)))
            || !self.tap_mods.is_empty()
    }
    pub fn flush_before_pointer(&mut self, input: &mut super::input::Input, out: &mut Vec<Value>, remote_first: bool) {
        self.reconcile_input(input);
        self.flush_modifiers(input, out, remote_first, false, if remote_first { 0 } else { MOD_SUPER }, true);
    }
    pub fn cancel_modifiers(&mut self, input: &mut super::input::Input, out: &mut Vec<Value>) {
        self.reconcile_input(input);
        for i in 0..self.held.len() {
            let was_forward = self.held[i].forward;
            self.held[i].forward = false;
            self.held[i].used = true;
            if was_forward {
                let m = self.held[i].mod_ref();
                if let Some(msg) = Self::release_mod(m, &self.held, &self.remote_held, input) { out.push(msg); }
            }
        }
        for scan in [
            Scancode::LCtrl, Scancode::LShift, Scancode::LAlt, Scancode::LGui,
            Scancode::RCtrl, Scancode::RShift, Scancode::RAlt, Scancode::RGui,
        ] {
            if let (_, Some(msg)) = input.release_synthetic_modifier(scan as i32) { out.push(msg); }
            if !self.remote_held.contains(&scan) && !self.held.iter().any(|h| h.forward && h.phys == Some(scan)) {
                if let Some(msg) = input.release_modifier_physical(scan as i32) { out.push(msg); }
            }
        }
        self.tap_mods.clear();
        self.released_context_mods.clear();
    }
    fn cancel_modifiers_mask(&mut self, mask: u8, input: &mut super::input::Input, out: &mut Vec<Value>) {
        self.reconcile_input(input);
        if mask == 0 { return; }
        for i in 0..self.held.len() {
            if modifier_bit(self.held[i].eff).is_some_and(|b| mask & b != 0) {
                let was_forward = self.held[i].forward;
                self.held[i].forward = false;
                self.held[i].used = true;
                if was_forward {
                    let m = self.held[i].mod_ref();
                    if let Some(msg) = Self::release_mod(m, &self.held, &self.remote_held, input) { out.push(msg); }
                }
            }
        }
        for scan in [
            Scancode::LCtrl, Scancode::LShift, Scancode::LAlt, Scancode::LGui,
            Scancode::RCtrl, Scancode::RShift, Scancode::RAlt, Scancode::RGui,
        ] {
            if modifier_bit(scan).is_some_and(|b| mask & b != 0) {
                if let (_, Some(msg)) = input.release_synthetic_modifier(scan as i32) { out.push(msg); }
                if !self.remote_held.contains(&scan) && !self.held.iter().any(|h| h.forward && h.phys == Some(scan)) {
                    if let Some(msg) = input.release_modifier_physical(scan as i32) { out.push(msg); }
                }
            }
        }
        self.tap_mods.retain(|t| !modifier_bit(t.eff).is_some_and(|b| mask & b != 0));
        self.released_context_mods.retain(|m| !modifier_bit(m.eff).is_some_and(|b| mask & b != 0));
    }
    pub fn should_replay_local(&self, chord: Shortcut, remote_first: bool,
                              local_list: &[Shortcut], remote_list: &[Shortcut]) -> bool {
        if remote_first {
            local_list.contains(&chord)
        } else {
            !(chord.can_encode_remote() && remote_list.contains(&chord)) &&
                (is_official_system_chord(chord) || self.matches_local_bind(chord))
        }
    }
    fn remote_whitelisted(chord: Shortcut, remote_list: &[Shortcut], input: &super::input::Input) -> bool {
        input.can_encode(chord.key as i32) && remote_list.contains(&chord)
    }
    fn dispatch_local_chord(&mut self, code: Scancode, chord: Shortcut, allow_unlisted_fallback: bool,
                            input: &mut super::input::Input, out: &mut Vec<Value>,
                            replay: &mut dyn FnMut(ReplayOp) -> bool) -> bool {
        let press_bind = self.resolve_press_local_bind_in(&self.active_submap, chord);
        if let Some((press_chord, press_target, _)) = press_bind {
            let next_submap = press_target.as_deref().unwrap_or(&self.active_submap).to_owned();
            let paired_release = self.resolve_release_local_bind_in(&next_submap, chord);
            let rel_universal = self.release_bind_is_universal_in(&next_submap, chord);
            self.mark_used();
            self.cancel_modifiers(input, out);
            if let Some((release_chord, release_target, _)) = paired_release {
                let ok = replay(ReplayOp::Hold(press_chord));
                if ok {
                    if let Some(target) = press_target { self.active_submap = target; }
                    self.push_held_release(code, chord.mods, press_chord, release_chord,
                        next_submap, rel_universal, release_target);
                }
                log::debug!("Local held shortcut replay: ok={}", ok);
            } else {
                let ok = replay(ReplayOp::Tap(press_chord));
                if ok { if let Some(target) = press_target { self.active_submap = target; } }
                log::debug!("Local shortcut replay: ok={}", ok);
            }
            return true;
        }
        let release_only = self.resolve_release_local_bind_in(&self.active_submap, chord);
        if let Some((release_chord, release_target, _)) = release_only {
            let rel_universal = self.release_bind_is_universal_in(&self.active_submap, chord);
            let origin_submap = self.active_submap.clone();
            self.mark_used();
            self.cancel_modifiers(input, out);
            self.pending_release.push(PendingReleaseKey {
                scan: code, mods: chord.mods, held_vk: false,
                op: ReplayOp::Tap(release_chord), origin_submap, universal: rel_universal,
                target_submap: release_target,
            });
            return true;
        }
        if allow_unlisted_fallback {
            self.mark_used();
            self.cancel_modifiers(input, out);
            let ok = replay(ReplayOp::Tap(chord));
            log::debug!("Local shortcut replay: ok={}", ok);
            return true;
        }
        false
    }
    pub fn handle_key_down(&mut self, code: Scancode, keymod: Mod, repeat: bool, remote_first: bool,
                           local_list: &[Shortcut], remote_list: &[Shortcut],
                           input: &mut super::input::Input, out: &mut Vec<Value>,
                           replay: &mut dyn FnMut(Shortcut) -> bool) {
        self.handle_key_down_op(code, keymod, repeat, remote_first, local_list, remote_list,
            input, out, &mut |op| replay(op.chord()));
    }
    pub fn handle_key_down_op(&mut self, code: Scancode, keymod: Mod, repeat: bool, remote_first: bool,
                              local_list: &[Shortcut], remote_list: &[Shortcut],
                              input: &mut super::input::Input, out: &mut Vec<Value>,
                              replay: &mut dyn FnMut(ReplayOp) -> bool) {
        self.reconcile_input(input);
        self.local_menu_mods.clear();
        self.remote_whitelist.clear();
        if remote_first {
            for s in local_list {
                if (s.mods & (MOD_SUPER | MOD_ALT)) != 0 && !self.local_menu_mods.contains(&s.mods) {
                    self.local_menu_mods.push(s.mods);
                }
            }
        } else {
            self.remote_whitelist.extend_from_slice(remote_list);
        }
        if let Some(eff_mod) = self.effective_modifier_scancode(code) {
            if repeat { return; }
            if !self.held.iter().any(|h| h.phys == Some(code)) {
                if let Some(pos) = self.pending_release.iter().position(|p| p.scan == code) {
                    let stale = self.pending_release.remove(pos);
                    stale.release_hold();
                }
                self.released_context_mods.clear();
                if !self.tap_mods.is_empty() {
                    self.flush_modifiers(input, out, remote_first, false, if remote_first { 0 } else { MOD_SUPER }, true);
                }
                let phys = keymod & phys_mod_mask();
                if !phys.is_empty() {
                    self.sync_modifiers_ignoring(phys, scancode_mod_flag(eff_mod), input, out);
                }
                let eff_bit = modifier_bit(eff_mod).unwrap_or(0);
                let cur_ref = ModRef { phys: Some(code), eff: eff_mod };
                if !remote_first {
                    self.refresh_active_submap_fast();
                    let pair_flag = match eff_mod {
                        Scancode::LCtrl => Mod::RCTRLMOD, Scancode::RCtrl => Mod::LCTRLMOD,
                        Scancode::LAlt => Mod::RALTMOD, Scancode::RAlt => Mod::LALTMOD,
                        Scancode::LShift => Mod::RSHIFTMOD, Scancode::RShift => Mod::LSHIFTMOD,
                        Scancode::LGui => Mod::RGUIMOD, Scancode::RGui => Mod::LGUIMOD,
                        _ => Mod::NOMOD,
                    };
                    let pair_held = keymod.intersects(pair_flag)
                        || self.held.iter().any(|h| h.phys != Some(code) && modifier_bit(h.eff) == Some(eff_bit));
                    let total_mods = self.held_mod_bits() | mods_from_sdl(keymod) | eff_bit;
                    if let Some((press_chord, press_target)) = self.find_modifier_press_bind(cur_ref, total_mods, pair_held) {
                        let next_submap = press_target.as_deref().unwrap_or(&self.active_submap).to_owned();
                        let paired_release = self.find_modifier_release_bind_in(&next_submap, cur_ref, total_mods, pair_held);
                        let rel_universal = self.modifier_release_bind_is_universal_in(&next_submap, cur_ref, total_mods, pair_held);
                        let seq = self.alloc_seq();
                        self.held.push(HeldMod {
                            phys: Some(code), eff: eff_mod, forward: false, used: true,
                            since: Instant::now(), seq,
                        });
                        self.mark_used();
                        self.cancel_modifiers(input, out);
                        if let Some((release_chord, release_target)) = paired_release {
                            let ok = replay(ReplayOp::Hold(press_chord));
                            if ok {
                                if let Some(target) = press_target { self.active_submap = target; }
                                self.push_held_release(code, 0, press_chord, release_chord,
                                    next_submap, rel_universal, release_target);
                            }
                            log::debug!("Local held modifier shortcut replay: ok={}", ok);
                        } else {
                            let ok = replay(ReplayOp::Tap(press_chord));
                            if ok { if let Some(target) = press_target { self.active_submap = target; } }
                            log::debug!("Local modifier shortcut replay: ok={}", ok);
                        }
                        return;
                    }
                }
                let now = Instant::now();
                if remote_first || eff_bit != MOD_SUPER {
                    for h in &mut self.held {
                        let is_super = modifier_bit(h.eff) == Some(MOD_SUPER);
                        if !h.forward && (remote_first || !is_super) {
                            h.used = false;
                            h.since = now;
                        }
                    }
                }
                let seq = self.alloc_seq();
                self.held.push(HeldMod {
                    phys: Some(code), eff: eff_mod, forward: false, used: false, since: now, seq,
                });
            }
            return;
        }
        let chord = Shortcut { mods: mods_from_sdl(keymod), key: code };
        if !remote_first || self.binds_loaded { self.refresh_active_submap_fast(); }
        if repeat {
            if self.pending_release.iter().any(|p| p.scan == code) {
                return;
            }
            if self.remote_held.contains(&code) || input.physical_held(code as i32) {
                if !self.suppress_remote {
                    if let Some(m) = input.key_repeat(code as i32) { out.push(m); }
                }
                return;
            }
            if remote_first {
                if local_list.contains(&chord) {
                    let resolved = if let Some(exact_press) = self.resolve_exact_local_bind(chord, false) {
                        Some(exact_press)
                    } else if self.resolve_exact_local_bind(chord, true).is_some() {
                        None
                    } else {
                        self.resolve_catchall_local_bind(chord, false)
                    };
                    if let Some((replay_chord, target, rep)) = resolved {
                        if rep {
                            self.cancel_modifiers(input, out);
                            let ok = replay(ReplayOp::Tap(replay_chord));
                            if ok { if let Some(target) = target { self.active_submap = target; } }
                            log::debug!("Local shortcut repeat replay: ok={}", ok);
                        }
                    } else if self.local_binds.is_empty() {
                        self.cancel_modifiers(input, out);
                        let ok = replay(ReplayOp::Tap(chord));
                        log::debug!("Local shortcut repeat replay: ok={}", ok);
                    }
                }
            } else if !Self::remote_whitelisted(chord, remote_list, input) {
                let resolved = if let Some(exact_press) = self.resolve_exact_local_bind(chord, false) {
                    Some(exact_press)
                } else if self.resolve_exact_local_bind(chord, true).is_some() {
                    None
                } else {
                    self.resolve_catchall_local_bind(chord, false)
                };
                if let Some((replay_chord, target, true)) = resolved {
                    self.cancel_modifiers(input, out);
                    let ok = replay(ReplayOp::Tap(replay_chord));
                    if ok { if let Some(target) = target { self.active_submap = target; } }
                    log::debug!("Local shortcut repeat replay: ok={}", ok);
                }
            }
            return;
        }
        if let Some(pos) = self.pending_release.iter().position(|p| p.scan == code) {
            let stale = self.pending_release.remove(pos);
            stale.release_hold();
        }
        self.sync_modifiers(keymod, input, out);
        if remote_first {
            if local_list.contains(&chord) {
                self.remote_held.retain(|&c| c != code);
                self.dispatch_local_chord(code, chord, true, input, out, replay);
                return;
            }
        } else if !Self::remote_whitelisted(chord, remote_list, input)
            && self.dispatch_local_chord(code, chord, is_official_system_chord(chord), input, out, replay)
        {
            self.remote_held.retain(|&c| c != code);
            return;
        }
        if self.suppress_remote {
            self.mark_used();
            return;
        }
        self.flush_modifiers(input, out, remote_first, false, 0, true);
        self.mark_used();
        if !self.remote_held.contains(&code) { self.remote_held.push(code); }
        if let Some(message) = input.key_non_modifier(code as i32, true) { out.push(message); }
    }
    pub fn handle_key_up(&mut self, code: Scancode, remote_first: bool, allow_tap: bool,
                         input: &mut super::input::Input, out: &mut Vec<Value>,
                         replay: &mut dyn FnMut(Shortcut) -> bool) {
        self.handle_key_up_op(code, remote_first, allow_tap, input, out, &mut |op| replay(op.chord()));
    }
    pub fn handle_key_up_with_mod(&mut self, code: Scancode, keymod: Mod, remote_first: bool, allow_tap: bool,
                                  input: &mut super::input::Input, out: &mut Vec<Value>,
                                  replay: &mut dyn FnMut(Shortcut) -> bool) {
        self.handle_key_up_with_mod_op(code, keymod, remote_first, allow_tap, input, out, &mut |op| replay(op.chord()));
    }
    pub fn handle_key_up_op(&mut self, code: Scancode, remote_first: bool, allow_tap: bool,
                            input: &mut super::input::Input, out: &mut Vec<Value>,
                            replay: &mut dyn FnMut(ReplayOp) -> bool) {
        self.handle_key_up_mod_op(code, None, remote_first, allow_tap, input, out, replay);
    }
    pub fn handle_key_up_with_mod_op(&mut self, code: Scancode, keymod: Mod, remote_first: bool, allow_tap: bool,
                                     input: &mut super::input::Input, out: &mut Vec<Value>,
                                     replay: &mut dyn FnMut(ReplayOp) -> bool) {
        self.handle_key_up_mod_op(code, Some(keymod), remote_first, allow_tap, input, out, replay);
    }
    fn handle_key_up_mod_op(&mut self, code: Scancode, keymod: Option<Mod>, remote_first: bool, allow_tap: bool,
                            input: &mut super::input::Input, out: &mut Vec<Value>,
                            replay: &mut dyn FnMut(ReplayOp) -> bool) {
        self.reconcile_input(input);
        let phys_idx = self.held.iter().position(|h| h.phys == Some(code));
        let inherited_still_held = phys_idx.is_none()
            && keymod.is_some_and(|km| {
                self.effective_modifier_scancode(code).is_some_and(|eff_mod| {
                    let flag = scancode_mod_flag(eff_mod);
                    !flag.is_empty()
                        && km.intersects(flag)
                        && !self.held.iter().any(|h| h.phys.is_some() && h.eff == eff_mod)
                })
            });
        let held_idx = phys_idx.or_else(|| {
            if inherited_still_held { return None; }
            let eff_mod = self.effective_modifier_scancode(code)?;
            self.held.iter().position(|h| h.phys.is_none() && h.eff == eff_mod)
        });
        if held_idx.is_some()
            || (!self.remote_held.contains(&code) && self.effective_modifier_scancode(code).is_some())
        {
            let pending_mod = self.pending_release.iter().position(|p| p.scan == code)
                .map(|i| self.pending_release.remove(i));
            let Some(index) = held_idx else {
                if let Some(pending) = pending_mod {
                    pending.release_hold();
                }
                if inherited_still_held {
                    if let Some(eff_mod) = self.effective_modifier_scancode(code) {
                        if input.physical_held(code as i32) {
                            let _ = input.press_synthetic_modifier(eff_mod as i32);
                            if let Some(message) = input.release_modifier_physical(code as i32) {
                                out.push(message);
                            }
                        }
                    }
                    if let Some(km) = keymod { self.seed_present_modifiers(km, input); }
                    return;
                }
                // A modifier may have been forwarded before exception routing became active.
                if let Some(eff_mod) = self.effective_modifier_scancode(code) {
                    let has_phys = self.held.iter().any(|h| h.forward && h.phys == Some(code));
                    let has_syn = self.held.iter().any(|h| h.forward && h.phys.is_none() && h.eff == eff_mod);
                    if !has_phys {
                        let msg = if has_syn {
                            input.release_modifier_physical(code as i32)
                        } else {
                            input.release_modifier_physical(code as i32)
                                .or_else(|| input.release_synthetic_modifier(eff_mod as i32).1)
                        };
                        if let Some(message) = msg { out.push(message); }
                    }
                }
                if let Some(km) = keymod { self.seed_present_modifiers(km, input); }
                return;
            };
            let held = self.held.remove(index);
            let eff_mod = held.eff;
            let held_ref = held.mod_ref();
            let keep_inherited = held.phys.is_some()
                && keymod.is_some_and(|km| {
                    let flag = scancode_mod_flag(eff_mod);
                    !flag.is_empty() && km.intersects(flag) && !self.held.iter().any(|h| h.eff == eff_mod)
                });
            if keep_inherited {
                if held.forward {
                    let _ = input.press_synthetic_modifier(eff_mod as i32);
                }
                self.held.push(HeldMod {
                    phys: None,
                    eff: eff_mod,
                    forward: held.forward,
                    used: true,
                    since: held.since,
                    seq: held.seq,
                });
            }
            if !remote_first && allow_tap { self.refresh_active_submap_fast(); }
            if let Some(pending) = pending_mod {
                if pending.held_vk {
                    if held.forward && !self.held.iter().any(|h| h.forward && h.mod_ref() == held_ref) {
                        if let Some(message) = Self::release_mod(held_ref, &self.held, &self.remote_held, input) { out.push(message); }
                    }
                    if allow_tap {
                        self.refresh_active_submap_fast();
                        let submap_ok = pending.universal || self.active_submap == pending.origin_submap;
                        let (op, target) = match pending.op {
                            ReplayOp::Release { held, chord }
                                if !submap_ok || (held != chord && self.held_mod_bits() != chord.mods) =>
                                (ReplayOp::Release { held, chord: held }, None),
                            op => (op, pending.target_submap.clone()),
                        };
                        let release_mods = pending.mods
                            | op.chord().mods
                            | op.held_chord().map_or(0, |h| h.mods)
                            | modifier_bit(eff_mod).unwrap_or(0);
                        self.cancel_modifiers_mask(release_mods, input, out);
                        let ok = replay(op);
                        if ok {
                            if let Some(target) = target { self.active_submap = target; }
                        } else {
                            pending.release_hold();
                        }
                        log::debug!("Local held modifier release replay: ok={}", ok);
                    } else {
                        pending.release_hold();
                    }
                    return;
                }
            }
            if held.forward {
                if !remote_first && allow_tap && !held.used {
                    let mut group = vec![held_ref];
                    for h in &self.held { group.push(h.mod_ref()); }
                    for t in &self.tap_mods { let r = t.mod_ref(); if !group.contains(&r) { group.push(r); } }
                    for &r in &self.released_context_mods { if !group.contains(&r) { group.push(r); } }
                    if let Some((replay_chord, target)) = self.find_modifier_release_bind(held_ref, &group) {
                        if !self.held.iter().any(|h| h.forward && h.mod_ref() == held_ref) {
                            if let Some(message) = Self::release_mod(held_ref, &self.held, &self.remote_held, input) { out.push(message); }
                        }
                        self.mark_used();
                        self.cancel_modifiers(input, out);
                        let ok = replay(ReplayOp::Tap(replay_chord));
                        if ok { if let Some(target) = target { self.active_submap = target; } }
                        log::debug!("Local modifier shortcut replay: ok={}", ok);
                        return;
                    }
                }
                let mut defer_for_local_bind = false;
                if !remote_first && allow_tap {
                    let unused_held: Vec<ModRef> = self.held.iter()
                        .filter(|h| !h.used && !h.forward)
                        .map(|h| h.mod_ref())
                        .collect();
                    if !unused_held.is_empty() {
                        let mut group = vec![held_ref];
                        for h in &self.held { group.push(h.mod_ref()); }
                        for t in &self.tap_mods { let r = t.mod_ref(); if !group.contains(&r) { group.push(r); } }
                        for &r in &self.released_context_mods { if !group.contains(&r) { group.push(r); } }
                        if self.find_modifier_group_bind(&group, &unused_held).is_some() {
                            defer_for_local_bind = true;
                            if !self.released_context_mods.contains(&held_ref) {
                                self.released_context_mods.push(held_ref);
                            }
                        }
                    }
                }
                let super_active = modifier_bit(eff_mod) == Some(MOD_SUPER);
                if allow_tap && !defer_for_local_bind {
                    if remote_first || (!super_active && !self.held.iter().any(|h| modifier_bit(h.eff) == Some(MOD_SUPER))) {
                        let skip_mods = if remote_first { self.pending_blacklisted_menu_mods() } else { MOD_SUPER };
                        self.flush_modifiers(input, out, remote_first, true, skip_mods, true);
                    } else {
                        self.released_context_mods.clear();
                        let mut taps = std::mem::take(&mut self.tap_mods);
                        taps.sort_by_key(|t| t.seq);
                        self.emit_remote_taps(&taps, remote_first, super_active, input, out);
                    }
                } else if !allow_tap {
                    self.tap_mods.clear();
                    self.released_context_mods.clear();
                }
                if !remote_first && super_active && !defer_for_local_bind {
                    for h in &mut self.held { if !h.forward { h.used = true; } }
                }
                if !defer_for_local_bind {
                    for h in &mut self.held { if h.forward { h.used = true; } }
                }
                if !self.held.iter().any(|h| h.forward && h.mod_ref() == held_ref) {
                    if let Some(message) = Self::release_mod(held_ref, &self.held, &self.remote_held, input) { out.push(message); }
                }
            } else if !held.used {
                if !remote_first && allow_tap {
                    let mut group = vec![held_ref];
                    for h in &self.held { group.push(h.mod_ref()); }
                    for t in &self.tap_mods { let r = t.mod_ref(); if !group.contains(&r) { group.push(r); } }
                    for &r in &self.released_context_mods { if !group.contains(&r) { group.push(r); } }
                    if let Some((replay_chord, target)) = self.find_modifier_release_bind(held_ref, &group) {
                        self.mark_used();
                        self.cancel_modifiers(input, out);
                        let ok = replay(ReplayOp::Tap(replay_chord));
                        if ok { if let Some(target) = target { self.active_submap = target; } }
                        log::debug!("Local modifier shortcut replay: ok={}", ok);
                        return;
                    }
                }
                let up_seq = self.alloc_seq();
                self.tap_mods.push(TapMod { phys: held.phys, eff: held.eff, since: held.since, seq: held.seq, up_seq });
            } else {
                self.tap_mods.clear();
                self.released_context_mods.clear();
                if !remote_first && modifier_bit(eff_mod) == Some(MOD_SUPER) {
                    for h in &mut self.held { if !h.forward { h.used = true; } }
                }
            }
            if self.held.is_empty() {
                let mut taps = std::mem::take(&mut self.tap_mods);
                taps.sort_by_key(|t| t.seq);
                let released_ctx = std::mem::take(&mut self.released_context_mods);
                if !taps.is_empty() && allow_tap {
                    let tap_refs: Vec<ModRef> = taps.iter().map(|t| t.mod_ref()).collect();
                    if !remote_first {
                        let mut group = tap_refs.clone();
                        for r in released_ctx { if !group.contains(&r) { group.push(r); } }
                        if let Some((replay_chord, target)) = self.find_modifier_group_bind(&group, &tap_refs) {
                            let ok = replay(ReplayOp::Tap(replay_chord));
                            if ok { if let Some(target) = target { self.active_submap = target; } }
                            log::debug!("Local modifier shortcut replay: ok={}", ok);
                            return;
                        }
                        if tap_refs.iter().any(|r| modifier_bit(r.eff) == Some(MOD_SUPER)) {
                            let effs: Vec<Scancode> = tap_refs.iter().map(|r| r.eff).collect();
                            if let Some(chord) = modifier_tap_shortcut(&effs) {
                                let ok = replay(ReplayOp::Tap(chord));
                                log::debug!("Local modifier replay: ok={}", ok);
                            }
                            return;
                        }
                    }
                    self.emit_remote_taps(&taps, remote_first, false, input, out);
                }
            }
            if let Some(km) = keymod { self.seed_present_modifiers(km, input); }
            return;
        }
        self.remote_held.retain(|&c| c != code);
        if let Some(index) = self.pending_release.iter().position(|p| p.scan == code) {
            let pending = self.pending_release.remove(index);
            if pending.held_vk {
                if allow_tap {
                    self.refresh_active_submap_fast();
                    let submap_ok = pending.universal || self.active_submap == pending.origin_submap;
                    let (op, target) = match pending.op {
                        ReplayOp::Release { held, chord }
                            if !submap_ok
                                || (held != chord
                                    && (self.held_mod_bits() != chord.mods
                                        || (self.active_submap != pending.origin_submap
                                            && self.resolve_press_local_bind_in(&self.active_submap, chord).is_some()))) =>
                            (ReplayOp::Release { held, chord: held }, None),
                        op => (op, pending.target_submap.clone()),
                    };
                    let release_mods = pending.mods
                        | op.chord().mods
                        | op.held_chord().map_or(0, |h| h.mods);
                    self.cancel_modifiers_mask(release_mods, input, out);
                    let ok = replay(op);
                    if ok {
                        if let Some(target) = target { self.active_submap = target; }
                    } else {
                        pending.release_hold();
                    }
                    log::debug!("Local held release shortcut replay: ok={}", ok);
                } else {
                    pending.release_hold();
                }
            } else if allow_tap && self.held_mod_bits() == pending.mods {
                self.refresh_active_submap_fast();
                let phys_chord = Shortcut { mods: pending.mods, key: pending.scan };
                if (pending.universal || self.active_submap == pending.origin_submap)
                    && self.resolve_press_local_bind_in(&self.active_submap, phys_chord).is_none()
                {
                    if let Some((release_chord, release_target, _)) =
                        self.resolve_release_local_bind_in(&self.active_submap, phys_chord)
                    {
                        let release_mods = pending.mods | release_chord.mods;
                        self.cancel_modifiers_mask(release_mods, input, out);
                        let ok = replay(ReplayOp::Tap(release_chord));
                        if ok { if let Some(target) = release_target { self.active_submap = target; } }
                        log::debug!("Local release shortcut replay: ok={}", ok);
                    }
                }
            }
            return;
        }
        if allow_tap && input.physical_held(code as i32) {
            let has_unflushed = !self.tap_mods.is_empty()
                || self.held.iter().any(|h| !h.forward && !h.used);
            let can_flush = if !has_unflushed {
                false
            } else if remote_first {
                true
            } else if self.held.iter().any(|h| modifier_bit(h.eff) == Some(MOD_SUPER))
                || self.tap_mods.iter().any(|t| modifier_bit(t.eff) == Some(MOD_SUPER))
                || self.has_pending_local_modifier_bind()
            {
                false
            } else {
                let mut pending_mods = self.held_mod_bits();
                for t in &self.tap_mods {
                    pending_mods |= modifier_bit(t.eff).unwrap_or(0);
                }
                self.refresh_active_submap_fast();
                let roll_chord = Shortcut { mods: pending_mods, key: code };
                Self::remote_whitelisted(roll_chord, &self.remote_whitelist, input)
                    || (!is_official_system_chord(roll_chord) && !self.matches_local_bind(roll_chord))
            };
            if can_flush {
                let skip_mods = if remote_first { self.pending_blacklisted_menu_mods() } else { MOD_SUPER };
                self.flush_modifiers(input, out, remote_first, true, skip_mods, false);
            }
        }
        if let Some(message) = input.key_non_modifier(code as i32, false) { out.push(message); }
        if let Some(km) = keymod { self.seed_present_modifiers(km, input); }
    }
    pub fn on_consumed_key(&mut self, code: Scancode, down: bool, input: &mut super::input::Input,
                           out: &mut Vec<Value>) {
        self.on_consumed_key_mod(code, None, down, input, out);
    }
    pub fn on_consumed_key_with_mod(&mut self, code: Scancode, keymod: Mod, down: bool,
                                    input: &mut super::input::Input, out: &mut Vec<Value>) {
        self.on_consumed_key_mod(code, Some(keymod), down, input, out);
    }
    fn on_consumed_key_mod(&mut self, code: Scancode, keymod: Option<Mod>, down: bool,
                           input: &mut super::input::Input, out: &mut Vec<Value>) {
        while let Some(pos) = self.pending_release.iter().position(|p| p.scan == code) {
            let pending = self.pending_release.remove(pos);
            pending.release_hold();
        }
        self.remote_held.retain(|&c| c != code);
        if down {
            self.cancel_modifiers(input, out);
        } else {
            let mut replay = |_| false;
            self.handle_key_up_mod_op(code, keymod, true, false, input, out, &mut replay);
        }
    }
}

impl Drop for ShortcutRouter {
    fn drop(&mut self) {
        if self.pending_release.iter().any(|p| p.held_vk) {
            release_all_local_holds();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(s: &str) -> Shortcut { Shortcut::parse(s).unwrap() }
    #[test] fn parses_aliases_and_formats_canonically() {
        assert_eq!(parse("super+tab"), Shortcut { mods: MOD_SUPER, key: Scancode::Tab });
        assert_eq!(parse("Ctrl + alt + t"), Shortcut { mods: MOD_CTRL | MOD_ALT, key: Scancode::T });
        assert_eq!(parse("Cmd+F4"), Shortcut { mods: MOD_SUPER, key: Scancode::F4 });
        assert_eq!(parse("PrintScreen"), Shortcut { mods: 0, key: Scancode::PrintScreen });
        assert_eq!(parse("super+tab").to_string(), "Super+Tab");
        assert_eq!(parse("Shift+Ctrl+minus").to_string(), "Ctrl+Shift+Minus");
        assert!(Shortcut::parse("Super").is_none());
        assert!(Shortcut::parse("Super+").is_none());
        assert!(Shortcut::parse("Super+Foo").is_none());
        assert!(Shortcut::parse("Ctrl+A+B").is_none());
    }
    #[test] fn official_system_shortcuts_match_the_linux_list() {
        for text in ["Super+A", "Super+Tab", "Alt+Tab", "Alt+Shift+Tab", "Alt+Esc", "Alt+F4",
                     "Ctrl+Esc", "Ctrl+Shift+Esc", "PrintScreen"] {
            assert!(is_official_system_chord(parse(text)), "{text}");
        }
        for text in ["Ctrl+A", "Alt+A", "Ctrl+Shift+Tab", "Ctrl+Alt+Delete", "Shift+PrintScreen",
                     "Alt+Ctrl+F4", "Ctrl+Alt+T"] {
            assert!(!is_official_system_chord(parse(text)), "{text}");
        }
    }
    #[test] fn maps_supported_keys_to_evdev() {
        assert_eq!(scancode_to_evdev(Scancode::A), Some(30));
        assert_eq!(scancode_to_evdev(Scancode::Tab), Some(15));
        assert_eq!(scancode_to_evdev(Scancode::F4), Some(62));
        assert_eq!(scancode_to_evdev(Scancode::LGui), Some(125));
        assert_eq!(scancode_to_evdev(Scancode::VolumeUp), Some(115));
    }
    #[test] fn parses_hyprland_binds_and_skips_mouse_submaps_and_unknown() {
        let value: Value = serde_json::from_str(r#"[
          {"modmask":64,"key":"TAB","keycode":0,"mouse":false,"submap":"","submap_universal":"false"},
          {"modmask":68,"key":"F","keycode":0,"mouse":false,"submap":"","submap_universal":"false"},
          {"modmask":64,"key":"Tab","keycode":0,"mouse":true,"submap":"","submap_universal":"false"},
          {"modmask":64,"key":"Tab","keycode":0,"mouse":false,"submap":"resize","submap_universal":"false"},
          {"modmask":64,"key":"","keycode":10,"mouse":false,"submap":"","submap_universal":"false"},
          {"modmask":2,"key":"Tab","keycode":0,"mouse":false,"submap":"","submap_universal":"false"},
          {"modmask":64,"key":"XF86AudioRaiseVolume","keycode":0,"mouse":false,"submap":"","submap_universal":"false"}
        ]"#).unwrap();
        let binds = hyprland_binds_from_json(&value);
        assert_eq!(binds.len(), 4);
        assert!(binds.contains(&Shortcut { mods: MOD_SUPER, key: Scancode::Tab }));
        assert!(binds.contains(&Shortcut { mods: MOD_SUPER | MOD_CTRL, key: Scancode::F }));
        assert!(binds.contains(&Shortcut { mods: MOD_SUPER, key: Scancode::Num1 }));
        assert!(binds.contains(&Shortcut { mods: MOD_SUPER, key: Scancode::VolumeUp }));
    }
    #[test] fn parses_lists_and_reports_invalid_counts() {
        let value = serde_json::json!(["Super+Tab", "bad", "super+tab", "Ctrl+Alt+T"]);
        let (list, invalid) = parse_shortcut_list(&value);
        assert_eq!(list, vec![parse("Super+Tab"), parse("Ctrl+Alt+T")]);
        assert_eq!(invalid, 1);
        assert_eq!(shortcut_list_json(&list), vec!["Super+Tab", "Ctrl+Alt+T"]);
    }
    fn key_event(code: Scancode, mods: Mod) -> (Scancode, Mod) { (code, mods) }
    #[test] fn remote_first_blacklist_replays_local_and_sends_the_rest() {
        use serde_json::json;
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let local = vec![parse("Super+F")];
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            let (code, mods) = key_event(Scancode::LGui, Mod::LGUIMOD);
            router.handle_key_down(code, mods, false, true, &local, &[], &mut input, &mut out, &mut replay);
            assert!(out.is_empty(), "modifier stays buffered before chord decision: {out:?}");
            let (code, mods) = key_event(Scancode::F, Mod::LGUIMOD);
            router.handle_key_down(code, mods, false, true, &local, &[], &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty(), "blacklisted chord is local: {out:?}");
        assert_eq!(replayed, vec![parse("Super+F")]);
        {
            let mut replay = |chord| { replayed.push(chord); true };
            let (code, mods) = key_event(Scancode::Space, Mod::LGUIMOD);
            router.handle_key_down(code, mods, false, true, &local, &[], &mut input, &mut out, &mut replay);
        }
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0x5b}), json!({"action":"kbd_press","key":0x20})]);
        assert_eq!(replayed.len(), 1);
    }
    #[test] fn local_first_whitelist_forwards_remote_and_replays_other_system_shortcuts() {
        use serde_json::json;
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let remote = vec![parse("Super+Tab")];
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::Tab, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
        }
        assert!(replayed.is_empty());
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0x5b}), json!({"action":"kbd_press","key":0x09})]);
        out.clear(); input.release_all();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::F, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![parse("Super+F")]);
    }
    #[test] fn remote_chord_buffers_then_forwards_modifiers_and_releases() {
        use serde_json::json;
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, true, &[], &[], &mut input, &mut out, &mut replay);
            assert!(out.is_empty());
            router.handle_key_down(Scancode::Tab, Mod::LGUIMOD, false, true, &[], &[], &mut input, &mut out, &mut replay);
            assert_eq!(out, vec![json!({"action":"kbd_press","key":0x5b}), json!({"action":"kbd_press","key":0x09})]);
            out.clear();
            router.handle_key_up(Scancode::Tab, true, true, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LGui, true, true, &mut input, &mut out, &mut replay);
        }
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0x09}), json!({"action":"kbd_release","key":0x5b})]);
        assert!(replayed.is_empty());
    }
    #[test] fn consumed_key_drops_buffered_modifiers_and_keeps_tracking() {
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LCtrl, Mod::LCTRLMOD, false, true, &[], &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LAlt, Mod::LCTRLMOD | Mod::LALTMOD, false, true, &[], &[], &mut input, &mut out, &mut |_| true);
        assert!(out.is_empty());
        router.on_consumed_key(Scancode::K, true, &mut input, &mut out);
        assert!(out.is_empty());
        router.handle_key_down(Scancode::C, Mod::LCTRLMOD | Mod::LALTMOD, false, true, &[], &[], &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            serde_json::json!({"action":"kbd_press","key":0xa2}),
            serde_json::json!({"action":"kbd_press","key":0xa4}),
            serde_json::json!({"action":"kbd_press","key":0x43}),
        ]);
    }
    #[test] fn local_first_meta_tap_replays_modifier_when_not_forwarded() {
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &[], &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![Shortcut { mods: 0, key: Scancode::LGui }]);
    }
    #[test] fn rebuilds_right_side_modifiers_and_releases_them() {
        use serde_json::json;
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::C, Mod::RCTRLMOD, false, true, &[], &[], &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa3}), json!({"action":"kbd_press","key":0x43})]);
        out.clear();
        router.handle_key_up(Scancode::RCtrl, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa3})]);
        assert!(router.held.is_empty());
    }
    #[test] fn pointer_restores_modifier_held_across_local_replay() {
        use serde_json::json;
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        let local = vec![parse("Ctrl+Super+F")];
        router.handle_key_down(Scancode::LCtrl, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LGui, Mod::LCTRLMOD | Mod::LGUIMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        // A local blacklisted chord with Ctrl held marks modifiers used and releases them remotely.
        router.handle_key_down(Scancode::F, Mod::LCTRLMOD | Mod::LGUIMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        out.clear();
        router.flush_before_pointer(&mut input, &mut out, true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa2}), json!({"action":"kbd_press","key":0x5b})]);
    }
    #[test] fn repeat_replays_locally_but_not_remotely_held_keys() {
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        let local = vec![parse("VolumeUp")];
        let mut replayed = Vec::new();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::VolumeUp, Mod::NOMOD, true, true, &local, &[], &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::Space, Mod::NOMOD, true, true, &local, &[], &mut input, &mut out, &mut replay);
        }
        assert_eq!(replayed, vec![parse("VolumeUp")]);
        assert!(out.is_empty());
    }
    #[test] fn replay_generated_filter_keeps_physical_typing() {
        let chord = parse("Super+F");
        assert!(is_replay_generated_key(chord, Scancode::F, Mod::LGUIMOD));
        assert!(is_replay_generated_key(chord, Scancode::LGui, Mod::LGUIMOD));
        assert!(!is_replay_generated_key(chord, Scancode::F, Mod::NOMOD));
        assert!(!is_replay_generated_key(chord, Scancode::RGui, Mod::RGUIMOD));
        assert!(!is_replay_generated_key(chord, Scancode::A, Mod::LGUIMOD));
        let multi = parse("Super+Shift+F");
        assert!(is_replay_generated_key(multi, Scancode::LShift, Mod::LGUIMOD | Mod::LSHIFTMOD));
        assert!(is_replay_generated_key(multi, Scancode::LGui, Mod::LGUIMOD | Mod::LSHIFTMOD));
        assert!(is_replay_generated_key(multi, Scancode::F, Mod::LGUIMOD | Mod::LSHIFTMOD));
        assert!(!is_replay_generated_key(multi, Scancode::LShift, Mod::LSHIFTMOD));
        assert!(!is_replay_generated_key(multi, Scancode::LGui, Mod::LGUIMOD));
        let single_super = Shortcut { mods: 0, key: Scancode::LGui };
        assert!(is_replay_generated_key(single_super, Scancode::LGui, Mod::LGUIMOD));
        assert!(is_replay_generated_key(single_super, Scancode::LGui, Mod::NOMOD));
        let super_shift = Shortcut { mods: MOD_SUPER, key: Scancode::LShift };
        assert!(is_replay_generated_key(super_shift, Scancode::LGui, Mod::LGUIMOD));
        assert!(is_replay_generated_key(super_shift, Scancode::LShift, Mod::LGUIMOD | Mod::LSHIFTMOD));
        assert!(!is_replay_generated_key(super_shift, Scancode::LShift, Mod::LSHIFTMOD));
    }
    fn age_held(router: &mut ShortcutRouter) {
        let old = Instant::now() - Duration::from_secs(1);
        for held in &mut router.held { held.since = old; }
        for tap in &mut router.tap_mods { tap.since = old; }
    }
    #[test] fn buffered_tap_is_flushed_before_releasing_forwarded_modifier() {
        use serde_json::json;
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &[parse("Super+F")], &[], &mut input, &mut out, &mut |_| true);
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa4})]);
        out.clear();
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &[parse("Super+F")], &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |_| true);
        assert!(out.is_empty());
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0xa0}),
            json!({"action":"kbd_release","key":0xa4}),
        ]);
        // Releasing the forwarded modifier first while the second modifier is still buffered must also preserve overlap.
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &[parse("Super+F")], &[], &mut input, &mut out, &mut |_| true);
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa4})]);
        out.clear();
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &[parse("Super+F")], &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0xa4}),
            json!({"action":"kbd_release","key":0xa0}),
        ]);
    }
    #[test] fn remote_first_unused_modifier_tap_forwards_press_and_release() {
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, true, &[parse("Super+F")], &[], &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LGui, true, true, &mut input, &mut out, &mut replay);
        }
        assert!(replayed.is_empty());
        assert_eq!(out, vec![
            serde_json::json!({"action":"kbd_press","key":0x5b}),
            serde_json::json!({"action":"kbd_release","key":0x5b}),
        ]);
    }
    #[test] fn modifier_keyup_from_before_routing_releases_remote_modifier() {
        let mut input = super::super::input::Input::new(false);
        input.key(Scancode::LCtrl as i32, true);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_up(Scancode::LCtrl, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![serde_json::json!({"action":"kbd_release","key":0xa2})]);
    }
    #[test] fn released_input_state_is_reconciled_before_next_chord() {
        use serde_json::json;
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LCtrl, Mod::LCTRLMOD, false, true, &[], &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::C, Mod::LCTRLMOD, false, true, &[], &[], &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa2}), json!({"action":"kbd_press","key":0x43})]);
        out.clear();
        let _ = input.release_all();
        router.handle_key_down(Scancode::C, Mod::LCTRLMOD, false, true, &[], &[], &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa2}), json!({"action":"kbd_press","key":0x43})]);
    }
    #[test] fn modifier_only_chord_preserves_overlap_in_remote_first() {
        use serde_json::json;
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &[parse("Super+F")], &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &[parse("Super+F")], &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa4}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0xa4}),
            json!({"action":"kbd_release","key":0xa0}),
        ]);
    }
    #[test] fn local_first_timeout_keeps_super_pending() {
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &[], &mut input, &mut out, &mut |_| true);
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, false);
        assert!(out.is_empty());
        let mut replayed = Vec::new();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![Shortcut { mods: 0, key: Scancode::LGui }]);
    }
    #[test] fn local_first_timeout_flushes_ordinary_modifier_holds_but_not_super_chords() {
        use serde_json::json;
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        // Hold W, then hold Shift past MOD_WAIT without pressing another key (e.g. Shift-to-sprint).
        router.handle_key_down(Scancode::W, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LShift, Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::W, Mod::LSHIFTMOD, true, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0x57})]);
        out.clear();
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, false);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa0})]);
        out.clear();
        router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa0})]);
        out.clear();
        // Holding Super+Shift past MOD_WAIT in local-first mode must still stay buffered locally.
        router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LShift, Mod::LGUIMOD | Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, false);
        assert!(out.is_empty());
        let mut replayed = Vec::new();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![Shortcut { mods: MOD_SUPER, key: Scancode::LShift }]);
    }
    #[test] fn local_first_official_chord_is_local_even_if_unbound() {
        let router = ShortcutRouter::new();
        let remote = vec![parse("Super+Tab")];
        assert!(router.should_replay_local(parse("Super+F"), false, &[], &remote));
        assert!(!router.should_replay_local(parse("Super+Tab"), false, &[], &remote));
        assert!(!router.should_replay_local(parse("Ctrl+C"), false, &[], &remote));
        assert!(router.should_replay_local(parse("Ctrl+Alt+T"), true, &[parse("Ctrl+Alt+T")], &[]));
    }
    #[test] fn pending_modifier_tap_flushes_before_next_chord_and_re_press() {
        use serde_json::json;
        let local = [parse("Super+F")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        // Alt+Shift tap followed immediately by Alt+C within MOD_WAIT.
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |_| true);
        assert!(out.is_empty());
        router.handle_key_down(Scancode::C, Mod::LALTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa4}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0xa0}),
            json!({"action":"kbd_press","key":0x43}),
        ]);
        // Re-pressing the tapped modifier before the next chord keeps both the tap and the held modifier.
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::C, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa4}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0xa0}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_press","key":0x43}),
        ]);
    }
    #[test] fn repeated_taps_under_held_modifier_do_not_collapse() {
        use serde_json::json;
        let local = [parse("Super+F")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        for _ in 0..2 {
            router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
            router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |_| true);
        }
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa4}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0xa0}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0xa0}),
            json!({"action":"kbd_release","key":0xa4}),
        ]);
        // Sequential taps of different modifiers under a held modifier keep separate overlaps (Alt+Shift then Alt+Ctrl).
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LCtrl, Mod::LALTMOD | Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LCtrl, true, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa4}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0xa0}),
            json!({"action":"kbd_press","key":0xa2}),
            json!({"action":"kbd_release","key":0xa2}),
            json!({"action":"kbd_release","key":0xa4}),
        ]);
    }
    #[test] fn local_first_multi_modifier_super_taps_stay_local() {
        let remote = [parse("Super+Tab")];
        for release_super_first in [false, true] {
            let mut input = super::super::input::Input::new(false);
            let mut router = ShortcutRouter::new();
            let mut out = Vec::new();
            let mut replayed = Vec::new();
            {
                let mut replay = |chord| { replayed.push(chord); true };
                router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
                router.handle_key_down(Scancode::LShift, Mod::LGUIMOD | Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
                if release_super_first {
                    router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut replay);
                    router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut replay);
                } else {
                    router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut replay);
                    router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut replay);
                }
            }
            assert!(out.is_empty(), "release_super_first={release_super_first}: {out:?}");
            assert_eq!(replayed, vec![Shortcut { mods: MOD_SUPER, key: Scancode::LShift }]);
        }
        // Tapping Super while holding a non-Super modifier before a remote chord must not leak Super remotely.
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LCtrl, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LGui, Mod::LCTRLMOD | Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::C, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            serde_json::json!({"action":"kbd_press","key":0xa2}),
            serde_json::json!({"action":"kbd_press","key":0x43}),
        ]);
    }
    #[test] fn active_hyprland_submap_keeps_submap_chords_and_exits_cleanly() {
        use serde_json::json;
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":64,"key":"R","keycode":0,"mouse":false,"submap":"","submap_universal":false,"dispatcher":"submap","arg":"resize"},
          {"modmask":0,"key":"right","keycode":0,"repeat":true,"mouse":false,"submap":"resize","submap_universal":false,"dispatcher":"resizeactive","arg":"10 0"},
          {"modmask":0,"key":"escape","keycode":0,"mouse":false,"submap":"resize","submap_universal":false,"dispatcher":"submap","arg":"reset"},
          {"modmask":0,"key":"XF86AudioRaiseVolume","keycode":0,"mouse":false,"submap":"","submap_universal":true,"dispatcher":"exec","arg":"vol"}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        // Before entering the submap, Right and Escape go to the remote host.
        router.handle_key_down(Scancode::Right, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::Right, false, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0x27}), json!({"action":"kbd_release","key":0x27})]);
        out.clear();
        // Enter the resize submap via Super+R.
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::R, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::R, false, true, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(router.active_submap, "resize");
        assert_eq!(replayed, vec![parse("Super+R")]);
        replayed.clear();
        // Inside resize, unmodified Right (initial + repeat), universal VolumeUp, and Escape stay local.
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::Right, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::Right, Mod::NOMOD, true, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::Right, false, true, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::VolumeUp, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::Escape, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::Escape, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![
            Shortcut { mods: 0, key: Scancode::Right },
            Shortcut { mods: 0, key: Scancode::Right },
            Shortcut { mods: 0, key: Scancode::VolumeUp },
            Shortcut { mods: 0, key: Scancode::Escape },
        ]);
        assert!(router.active_submap.is_empty());
        // After exiting resize, Right and Escape forward remotely again.
        router.handle_key_down(Scancode::Escape, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0x1b})]);
    }
    #[cfg(unix)]
    #[test] fn queries_hyprland_submap_socket_and_normalizes_default() {
        use std::io::{Read, Write};
        let dir = std::env::temp_dir().join(format!("uu-hypr-submap-{}-{}", std::process::id(), rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let sock = dir.join(".socket.sock");
        let listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        let handle = std::thread::spawn(move || {
            for reply in ["resize\n", "default\n"] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req = [0u8; 16];
                let n = stream.read(&mut req).unwrap();
                assert_eq!(&req[..n], b"submap");
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        assert_eq!(query_hyprland_submap_socket(&sock).as_deref(), Some("resize"));
        assert_eq!(query_hyprland_submap_socket(&sock).as_deref(), Some(""));
        handle.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test] fn symbol_binds_follow_active_layout_while_keycode_binds_stay_physical() {
        use serde_json::json;
        fn qwertz_keymap(code: Scancode) -> i32 {
            match code {
                Scancode::Y => 'z' as i32,
                Scancode::Z => 'y' as i32,
                Scancode::Semicolon => 'ö' as i32,
                Scancode::NonUsBackslash => '<' as i32,
                other => us_keycode_for_scancode(other),
            }
        }
        // Alt+Z (symbol bind), Alt+odiaeresis (non-US symbol bind), Alt+less (ISO key),
        // and Ctrl+code:29 (evdev 21 = physical Scancode::Y).
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":8,"key":"Z","keycode":0,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":8,"key":"odiaeresis","keycode":0,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":8,"key":"less","keycode":0,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":4,"key":"","keycode":29,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.set_keymap(qwertz_keymap);
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        // Physical Alt+Y on QWERTZ produces logical Alt+Z -> kept local with z/Z replay keysyms.
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::Y, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::Y, false, true, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LAlt, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![Shortcut { mods: MOD_ALT, key: Scancode::Y }]);
        assert_eq!(router.replay_keysyms(replayed[0]), ('z' as u32, 'Z' as u32));
        replayed.clear();
        // Non-US symbols (`ö` on Semicolon and `<` on ISO NonUsBackslash) also match and synthesize XKB keysyms.
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::Semicolon, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::Semicolon, false, true, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::NonUsBackslash, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::NonUsBackslash, false, true, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LAlt, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![
            Shortcut { mods: MOD_ALT, key: Scancode::Semicolon },
            Shortcut { mods: MOD_ALT, key: Scancode::NonUsBackslash },
        ]);
        assert_eq!(router.replay_keysyms(replayed[0]), ('ö' as u32, 'Ö' as u32));
        assert_eq!(router.replay_keysyms(replayed[1]), ('<' as u32, '<' as u32));
        replayed.clear();
        // Physical Alt+Z on QWERTZ is logical Alt+Y (not bound locally) -> forwarded remotely.
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::Z, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa4}), json!({"action":"kbd_press","key":0x5a})]);
        router.handle_key_up(Scancode::Z, false, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LAlt, false, true, &mut input, &mut out, &mut |_| true);
        out.clear();
        // Explicit keycode bind Ctrl+code:29 stays physical (Scancode::Y) under QWERTZ, and Ctrl+Z goes remote.
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LCtrl, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::Y, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::Y, false, true, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LCtrl, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![Shortcut { mods: MOD_CTRL, key: Scancode::Y }]);
    }
    #[test] fn modifier_only_compositor_binds_stay_local_on_press_and_release() {
        use serde_json::json;
        let remote = [parse("Super+Tab")];
        // Press-triggered `bind = ALT, Shift_L` (and paired `bind = SHIFT, Shift_R`) replay on press.
        let press_json: Value = serde_json::from_str(r#"[
          {"modmask":8,"key":"Shift_L","keycode":0,"release":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":1,"key":"Shift_R","keycode":0,"release":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&press_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LAlt, false, true, &mut input, &mut out, &mut replay);
            // Single RShift alone must not fire `bind = SHIFT, Shift_R`, whereas LShift+RShift fires it.
            router.handle_key_down(Scancode::RShift, Mod::RSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::RShift, false, true, &mut input, &mut out, &mut replay);
            out.clear();
            router.handle_key_down(Scancode::LShift, Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::RShift, Mod::LSHIFTMOD | Mod::RSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::RShift, false, true, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![
            Shortcut { mods: MOD_ALT, key: Scancode::LShift },
            Shortcut { mods: MOD_SHIFT, key: Scancode::RShift },
        ]);
        // Release-triggered `bindr = ALT, Shift_L` replays on modifier-only tap (either release order,
        // even past MOD_WAIT), while still forwarding Alt+Shift+C remotely when a regular key is pressed.
        let release_json: Value = serde_json::from_str(r#"[
          {"modmask":8,"key":"Shift_L","keycode":0,"release":true,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        for release_alt_first in [false, true] {
            let mut input = super::super::input::Input::new(false);
            let mut router = ShortcutRouter::new();
            router.local_binds = parse_hyprland_binds(&release_json);
            let mut out = Vec::new();
            let mut replayed = Vec::new();
            {
                let mut replay = |chord| { replayed.push(chord); true };
                router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
                router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
                age_held(&mut router);
                router.flush_expired(&mut input, &mut out, false);
                assert!(out.is_empty());
                if release_alt_first {
                    router.handle_key_up(Scancode::LAlt, false, true, &mut input, &mut out, &mut replay);
                    router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut replay);
                } else {
                    router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut replay);
                    router.handle_key_up(Scancode::LAlt, false, true, &mut input, &mut out, &mut replay);
                }
            }
            assert!(out.is_empty(), "release_alt_first={release_alt_first}: {out:?}");
            assert_eq!(replayed, vec![Shortcut { mods: MOD_ALT, key: Scancode::LShift }]);
        }
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&release_json);
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::C, Mod::LALTMOD | Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa4}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_press","key":0x43}),
        ]);
    }
    #[test] fn whitelisted_remote_chord_suppresses_local_modifier_release_bind() {
        use serde_json::json;
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":64,"key":"Super_L","keycode":0,"release":true,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::Tab, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::Tab, false, true, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(replayed.is_empty(), "whitelisted Super+Tab must not trigger Super_L release bind: {replayed:?}");
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0x5b}),
            json!({"action":"kbd_press","key":0x09}),
            json!({"action":"kbd_release","key":0x09}),
            json!({"action":"kbd_release","key":0x5b}),
        ]);
        // A standalone Super_L tap afterwards still triggers the local Super_L release bind.
        out.clear();
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![Shortcut { mods: 0, key: Scancode::LGui }]);
    }
    #[test] fn release_only_and_non_repeating_local_binds_follow_compositor_flags() {
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":64,"key":"F","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":0,"key":"XF86AudioRaiseVolume","keycode":0,"release":false,"repeat":true,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":64,"key":"P","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":8,"key":"Z","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        // Non-repeating `bind = SUPER, F` replays once on initial press and ignores repeats.
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::F, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::F, Mod::LGUIMOD, true, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::F, Mod::LGUIMOD, true, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::F, false, true, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![parse("Super+F")]);
        replayed.clear();
        // Repeatable `binde = , XF86AudioRaiseVolume` replays on initial press and repeats.
        {
            let mut replay = |chord| { replayed.push(chord); true };
            router.handle_key_down(Scancode::VolumeUp, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_down(Scancode::VolumeUp, Mod::NOMOD, true, false, &[], &remote, &mut input, &mut out, &mut replay);
            router.handle_key_up(Scancode::VolumeUp, false, true, &mut input, &mut out, &mut replay);
        }
        assert!(out.is_empty());
        assert_eq!(replayed, vec![parse("VolumeUp"), parse("VolumeUp")]);
        replayed.clear();
        // Release-only `bindr = SUPER, P` and `bindr = ALT, Z` stay pending while held (even across repeats
        // and MOD_WAIT) and replay only upon physical key-up.
        router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::P, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::P, Mod::LGUIMOD, true, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(replayed.is_empty(), "release-only Super+P must not replay on keydown");
        router.handle_key_up(Scancode::P, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert_eq!(replayed, vec![parse("Super+P")]);
        router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(out.is_empty());
        assert_eq!(replayed, vec![parse("Super+P")]);
        replayed.clear();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::Z, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, false);
        assert!(out.is_empty());
        assert!(replayed.is_empty());
        router.handle_key_up(Scancode::Z, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert_eq!(replayed, vec![parse("Alt+Z")]);
        router.handle_key_up(Scancode::LAlt, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(out.is_empty());
        assert_eq!(replayed, vec![parse("Alt+Z")]);
    }
    #[test] fn paired_press_and_release_binds_hold_until_physical_keyup_and_blacklist_respects_repeat() {
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":0,"key":"F8","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":0,"key":"F8","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":64,"key":"F","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":0,"key":"XF86AudioRaiseVolume","keycode":0,"release":false,"repeat":true,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut ops = Vec::new();
        // Paired F8 press+release holds the virtual key across repeats until physical F8 key-up.
        router.handle_key_down_op(Scancode::F8, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::F8, Mod::NOMOD, true, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Hold(parse("F8"))], "release phase must not run while F8 is held");
        router.handle_key_up_op(Scancode::F8, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![
            ReplayOp::Hold(parse("F8")),
            ReplayOp::Release { held: parse("F8"), chord: parse("F8") },
        ]);
        assert!(out.is_empty());
        // Remote-first blacklist with loaded compositor binds suppresses repeats on `repeat:false`
        // (`Super+F`) while keeping repeats on `repeat:true` (`VolumeUp`).
        let local = [parse("Super+F"), parse("VolumeUp")];
        ops.clear();
        router.handle_key_down_op(Scancode::LGui, Mod::LGUIMOD, false, true, &local, &[], &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::F, Mod::LGUIMOD, false, true, &local, &[], &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::F, Mod::LGUIMOD, true, true, &local, &[], &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::F, true, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::LGui, true, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Tap(parse("Super+F"))]);
        ops.clear();
        router.handle_key_down_op(Scancode::VolumeUp, Mod::NOMOD, false, true, &local, &[], &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::VolumeUp, Mod::NOMOD, true, true, &local, &[], &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::VolumeUp, true, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Tap(parse("VolumeUp")), ReplayOp::Tap(parse("VolumeUp"))]);
    }
    #[test] fn fresh_modifier_bind_resolves_after_earlier_remote_chord_under_same_hold() {
        use serde_json::json;
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":4,"key":"Shift_L","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":4,"key":"Control_L","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        // Send Ctrl+C remotely, release C while keeping Ctrl held, then press Shift_L:
        // fresh Ctrl+Shift_L press bind runs locally (releasing remote Ctrl), while releasing Ctrl
        // afterwards still does not trigger Control_L's standalone release bind, and a subsequent
        // Ctrl+V while still holding Ctrl re-presses Ctrl remotely.
        router.handle_key_down(Scancode::LCtrl, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::C, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::C, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa2}),
            json!({"action":"kbd_press","key":0x43}),
            json!({"action":"kbd_release","key":0x43}),
        ]);
        out.clear();
        router.handle_key_down(Scancode::LShift, Mod::LCTRLMOD | Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
        assert_eq!(replayed, vec![Shortcut { mods: MOD_CTRL, key: Scancode::LShift }]);
        out.clear();
        replayed.clear();
        router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::V, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::V, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::LCtrl, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(replayed.is_empty());
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa2}),
            json!({"action":"kbd_press","key":0x56}),
            json!({"action":"kbd_release","key":0x56}),
            json!({"action":"kbd_release","key":0xa2}),
        ]);
        // Same flow with a release-triggered `bindr = CTRL, Shift_L`: fresh Shift_L tap under held Ctrl triggers locally.
        let release_binds_json: Value = serde_json::from_str(r#"[
          {"modmask":4,"key":"Shift_L","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":4,"key":"Control_L","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&release_binds_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        router.handle_key_down(Scancode::LCtrl, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::C, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::C, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        out.clear();
        router.handle_key_down(Scancode::LShift, Mod::LCTRLMOD | Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, false);
        assert!(out.is_empty());
        router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
        assert_eq!(replayed, vec![Shortcut { mods: MOD_CTRL, key: Scancode::LShift }]);
        out.clear();
        replayed.clear();
        router.handle_key_up(Scancode::LCtrl, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(out.is_empty());
        assert!(replayed.is_empty());
    }
    #[test] fn fresh_modifier_tap_after_local_chord_forwards_remote_overlap() {
        use serde_json::json;
        let local = [parse("Ctrl+F")];
        for release_shift_first in [true, false] {
            let mut input = super::super::input::Input::new(false);
            let mut router = ShortcutRouter::new();
            let mut out = Vec::new();
            let mut replayed = Vec::new();
            // Locally replay blacklisted Ctrl+F, release F while keeping Ctrl held, then tap Shift
            // and release Ctrl within MOD_WAIT: the fresh Ctrl+Shift gesture must forward remotely.
            router.handle_key_down(Scancode::LCtrl, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
            router.handle_key_down(Scancode::F, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
            router.handle_key_up(Scancode::F, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
            assert_eq!(replayed, vec![parse("Ctrl+F")]);
            assert!(out.is_empty());
            replayed.clear();
            router.handle_key_down(Scancode::LShift, Mod::LCTRLMOD | Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
            if release_shift_first {
                router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
                router.handle_key_up(Scancode::LCtrl, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
            } else {
                router.handle_key_up(Scancode::LCtrl, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
                router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
            }
            let (r1, r2) = if release_shift_first { (0xa0, 0xa2) } else { (0xa2, 0xa0) };
            assert_eq!(out, vec![
                json!({"action":"kbd_press","key":0xa2}),
                json!({"action":"kbd_press","key":0xa0}),
                json!({"action":"kbd_release","key":r1}),
                json!({"action":"kbd_release","key":r2}),
            ]);
            assert!(replayed.is_empty());
        }
    }
    #[test] fn forwarded_modifier_released_first_preserves_pending_local_release_bind() {
        use serde_json::json;
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":8,"key":"Shift_L","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        // Hold Alt past MOD_WAIT (so Alt is forwarded), press Shift_L, then release Alt before Shift_L:
        // Shift_L must not leak remotely and releasing Shift_L must still trigger `bindr = ALT, Shift_L`.
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, false);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa4})]);
        out.clear();
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::LAlt, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa4})]);
        out.clear();
        router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(out.is_empty());
        assert_eq!(replayed, vec![Shortcut { mods: MOD_ALT, key: Scancode::LShift }]);
        // If instead of releasing Shift_L as a modifier-only tap the user presses C (`Shift+C`),
        // only Shift+C is sent remotely (without re-pressing the already-released Alt).
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, false);
        out.clear();
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::LAlt, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        out.clear();
        router.handle_key_down(Scancode::C, Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(replayed.is_empty());
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_press","key":0x43}),
        ]);
    }
    #[test] fn remotely_held_key_repeats_do_not_redirect_into_local_chord() {
        use serde_json::json;
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":8,"key":"Up","keycode":0,"release":false,"repeat":true,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        // Press Up unmodified (routed remotely), then press Alt while Up is still repeating:
        // repeats belong to the active remote Up hold and must not trigger local Alt+Up.
        router.handle_key_down(Scancode::Up, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0x26})]);
        out.clear();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::Up, Mod::LALTMOD, true, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(replayed.is_empty());
        assert!(out.is_empty());
        // Once physical Up is released and re-pressed with Alt held, local Alt+Up and its repeats run.
        router.handle_key_up(Scancode::Up, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0x26})]);
        out.clear();
        router.handle_key_down(Scancode::Up, Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::Up, Mod::LALTMOD, true, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(out.is_empty());
        assert_eq!(replayed, vec![parse("Alt+Up"), parse("Alt+Up")]);
    }
    #[test] fn unrelated_consumed_hud_hotkeys_retain_pending_local_releases() {
        let remote = [parse("Super+Tab")];
        // Release-only F8 binding survives an intervening consumed Ctrl+Alt+G HUD toggle.
        let release_only_json: Value = serde_json::from_str(r#"[
          {"modmask":0,"key":"F8","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&release_only_json);
        let mut out = Vec::new();
        let mut ops = Vec::new();
        router.handle_key_down_op(Scancode::F8, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::LCtrl, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::LAlt, Mod::LCTRLMOD | Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.on_consumed_key(Scancode::G, true, &mut input, &mut out);
        router.handle_key_up_op(Scancode::G, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::LAlt, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::LCtrl, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert!(ops.is_empty());
        router.handle_key_up_op(Scancode::F8, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Tap(parse("F8"))]);
        assert!(out.is_empty());
        // Paired press+release F8 binding keeps its virtual hold across Ctrl+Alt+G until physical F8 key-up.
        let paired_json: Value = serde_json::from_str(r#"[
          {"modmask":0,"key":"F8","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":0,"key":"F8","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&paired_json);
        let mut out = Vec::new();
        let mut ops = Vec::new();
        router.handle_key_down_op(Scancode::F8, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Hold(parse("F8"))]);
        router.handle_key_down_op(Scancode::LCtrl, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::LAlt, Mod::LCTRLMOD | Mod::LALTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.on_consumed_key(Scancode::G, true, &mut input, &mut out);
        router.handle_key_up_op(Scancode::G, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::LAlt, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::LCtrl, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Hold(parse("F8"))]);
        router.handle_key_up_op(Scancode::F8, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![
            ReplayOp::Hold(parse("F8")),
            ReplayOp::Release { held: parse("F8"), chord: parse("F8") },
        ]);
        assert!(out.is_empty());
        // Consuming F8's own key-up (e.g. released while the HUD menu is open) still cancels F8's pending state.
        ops.clear();
        router.handle_key_down_op(Scancode::F8, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.on_consumed_key(Scancode::F8, false, &mut input, &mut out);
        router.handle_key_up_op(Scancode::F8, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Hold(parse("F8"))]);
    }
    #[test] fn paired_remapped_symbol_press_and_physical_release_tracks_held_replay_key() {
        fn caps_as_escape(code: Scancode) -> i32 {
            if code == Scancode::CapsLock { 0x1b } else { us_keycode_for_scancode(code) }
        }
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":0,"key":"Escape","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":0,"key":"","keycode":66,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.set_keymap(caps_as_escape);
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut ops = Vec::new();
        let esc = Shortcut { mods: 0, key: Scancode::Escape };
        let caps = Shortcut { mods: 0, key: Scancode::CapsLock };
        router.handle_key_down_op(Scancode::CapsLock, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Hold(esc)]);
        router.handle_key_up_op(Scancode::CapsLock, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![
            ReplayOp::Hold(esc),
            ReplayOp::Release { held: esc, chord: caps },
        ]);
        assert_eq!(ops[1].held_chord().and_then(Shortcut::evdev_key), Some(1));
        assert_eq!(ops[1].chord().evdev_key(), Some(58));
        assert!(out.is_empty());
        // Asynchronous hold failure cancels the pending CapsLock entry by its held Escape chord.
        ops.clear();
        router.handle_key_down_op(Scancode::CapsLock, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.cancel_held_release(esc);
        router.handle_key_up_op(Scancode::CapsLock, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Hold(esc)]);
        assert!(out.is_empty());
    }
    #[test] fn activating_routing_from_consumed_toggle_seeds_modifiers_for_pointer_flush() {
        use serde_json::json;
        let mut input = super::super::input::Input::new(false);
        let _ = input.key(Scancode::LCtrl as i32, true);
        let _ = input.key(Scancode::LAlt as i32, true);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        // Simulate activating routing on consumed Ctrl+Alt+K, releasing Alt, then Ctrl-clicking.
        router.reset();
        router.sync_physical_modifiers(Mod::LCTRLMOD | Mod::LALTMOD, &mut input, &mut out);
        router.on_consumed_key(Scancode::K, true, &mut input, &mut out);
        assert_eq!(out, vec![
            json!({"action":"kbd_release","key":0xa2}),
            json!({"action":"kbd_release","key":0xa4}),
        ]);
        out.clear();
        router.handle_key_up(Scancode::K, true, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |_| true);
        assert!(out.is_empty());
        assert!(router.needs_pointer_flush(&input, true));
        router.flush_before_pointer(&mut input, &mut out, true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa2})]);
        out.clear();
        router.handle_key_up(Scancode::LCtrl, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
    }
    #[test] fn suppress_remote_allows_local_chords_and_blocks_remote_forwarding() {
        use serde_json::json;
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        let mut ops = Vec::new();
        // Pre-held remote W before opening the control center must still release on KeyUp.
        router.handle_key_down_op(Scancode::W, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0x57})]);
        out.clear();
        router.set_suppress_remote(true);
        router.handle_key_up_op(Scancode::W, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0x57})]);
        out.clear();
        // Local Super+F and standalone Super tap still replay locally while remote forwarding is suppressed.
        router.handle_key_down_op(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::F, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::F, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::LGui, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Tap(parse("Super+F"))]);
        assert!(out.is_empty());
        ops.clear();
        router.handle_key_down_op(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::LGui, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Tap(Shortcut { mods: 0, key: Scancode::LGui })]);
        assert!(out.is_empty());
        ops.clear();
        // Whitelisted remote Super+Tab, plain keys, and non-local modifier taps do not replay or leak remotely.
        router.handle_key_down_op(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::Tab, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::Tab, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::LGui, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::A, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::A, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::LCtrl, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::LCtrl, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert!(ops.is_empty());
        assert!(out.is_empty());
    }
    #[test] fn releasing_remote_key_flushes_buffered_modifier_to_preserve_overlap() {
        use serde_json::json;
        let local = [parse("Super+F")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        // Remote-first: W↓, Shift↓, W↑, Shift↑ within MOD_WAIT preserves W+Shift overlap.
        router.handle_key_down(Scancode::W, Mod::NOMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::LShift, Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::W, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(replayed.is_empty());
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0x57}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0x57}),
            json!({"action":"kbd_release","key":0xa0}),
        ]);
        // Already-used local shortcut modifier under a held remote key must not leak when W releases.
        out.clear();
        router.handle_key_down(Scancode::W, Mod::NOMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::F, Mod::LGUIMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::F, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::W, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::LGui, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert_eq!(replayed, vec![parse("Super+F")]);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0x57}),
            json!({"action":"kbd_release","key":0x57}),
        ]);
    }
    #[test] fn inherited_modifier_snapshot_is_reconciled_before_fresh_modifier_bind() {
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":8,"key":"Shift_L","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        for release_shift_first in [true, false] {
            let mut input = super::super::input::Input::new(false);
            let mut router = ShortcutRouter::new();
            router.local_binds = parse_hyprland_binds(&binds_json);
            router.reset();
            let mut out = Vec::new();
            let mut replayed = Vec::new();
            // Regain focus with Alt already held (no Alt keydown event) and tap Shift_L.
            router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
            if release_shift_first {
                router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
                router.handle_key_up(Scancode::LAlt, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
            } else {
                router.handle_key_up(Scancode::LAlt, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
                router.handle_key_up(Scancode::LShift, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
            }
            assert!(out.is_empty(), "release_shift_first={release_shift_first}: {out:?}");
            assert_eq!(replayed, vec![Shortcut { mods: MOD_ALT, key: Scancode::LShift }]);
        }
    }
    #[test] fn xkb_menu_symbol_maps_to_application_scancode_while_xf86menukb_maps_to_menu() {
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":0,"key":"Menu","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":64,"key":"XF86MenuKB","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        router.handle_key_down(Scancode::Application, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::Application, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(out.is_empty());
        assert_eq!(replayed, vec![Shortcut { mods: 0, key: Scancode::Application }]);
        assert_eq!(replayed[0].evdev_key(), Some(127));
        replayed.clear();
        router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::Menu, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::Menu, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::LGui, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(out.is_empty());
        assert_eq!(replayed, vec![Shortcut { mods: MOD_SUPER, key: Scancode::Menu }]);
        assert_eq!(replayed[0].evdev_key(), Some(139));
    }
    #[test] fn blacklisted_super_prefix_held_past_timeout_does_not_emit_remote_win_tap() {
        use serde_json::json;
        let local = [parse("Super+F")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        // Hold Super past MOD_WAIT and press blacklisted F: no Win↓/Win↑ tap may reach the remote host.
        router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, true);
        assert!(out.is_empty());
        router.handle_key_down(Scancode::F, Mod::LGUIMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::F, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::LGui, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(replayed, vec![parse("Super+F")]);
        // Holding Super past MOD_WAIT and pressing non-blacklisted E still forwards Win+E remotely.
        replayed.clear();
        router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, true);
        router.handle_key_down(Scancode::E, Mod::LGUIMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::E, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::LGui, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(replayed.is_empty());
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0x5b}),
            json!({"action":"kbd_press","key":0x45}),
            json!({"action":"kbd_release","key":0x45}),
            json!({"action":"kbd_release","key":0x5b}),
        ]);
        // Holding Super past MOD_WAIT and releasing it alone still opens the remote Start menu.
        out.clear();
        router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, true, &local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, true);
        router.handle_key_up(Scancode::LGui, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(replayed.is_empty());
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0x5b}),
            json!({"action":"kbd_release","key":0x5b}),
        ]);
        // Blacklisted Alt+Tab also keeps Alt buffered past MOD_WAIT so Windows menu bars do not see Alt↓/Alt↑.
        out.clear();
        let alt_local = [parse("Alt+Tab")];
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &alt_local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, true);
        assert!(out.is_empty());
        router.handle_key_down(Scancode::Tab, Mod::LALTMOD, false, true, &alt_local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::Tab, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(replayed, vec![parse("Alt+Tab")]);
        // Non-blacklisted Alt+F and bare Alt release after MOD_WAIT still forward to the remote host.
        replayed.clear();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &alt_local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, true);
        router.handle_key_down(Scancode::F, Mod::LALTMOD, false, true, &alt_local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::F, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(replayed.is_empty());
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa4}),
            json!({"action":"kbd_press","key":0x46}),
            json!({"action":"kbd_release","key":0x46}),
            json!({"action":"kbd_release","key":0xa4}),
        ]);
        out.clear();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &alt_local, &[], &mut input, &mut out, &mut |c| { replayed.push(c); true });
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, true);
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(replayed.is_empty());
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa4}),
            json!({"action":"kbd_release","key":0xa4}),
        ]);
    }
    #[test] fn completed_tap_under_already_forwarded_modifier_expires_independently() {
        use serde_json::json;
        let local = [parse("Super+F")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa4})]);
        out.clear();
        // Tap Shift while keeping already-forwarded Alt held; once Shift's tap expires,
        // Shift↓ Shift↑ must emit without waiting for Alt to be released.
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |_| true);
        assert!(out.is_empty());
        age_held(&mut router);
        router.flush_expired(&mut input, &mut out, true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0xa0}),
        ]);
        out.clear();
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa4})]);
    }
    #[test] fn paired_local_hold_release_preserves_unrelated_remote_modifiers() {
        use serde_json::json;
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":0,"key":"F8","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":0,"key":"F8","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":0,"key":"Super_L","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":0,"key":"Super_L","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut ops = Vec::new();
        // Hold local F8, then hold Shift+W remotely, then release only F8 while Shift+W keep repeating.
        router.handle_key_down_op(Scancode::F8, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        let f8 = Shortcut { mods: 0, key: Scancode::F8 };
        assert_eq!(ops, vec![ReplayOp::Hold(f8)]);
        assert!(out.is_empty());
        router.handle_key_down_op(Scancode::LShift, Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::W, Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_press","key":0x57}),
        ]);
        out.clear();
        ops.clear();
        router.handle_key_up_op(Scancode::F8, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Release { held: f8, chord: f8 }]);
        assert!(out.is_empty(), "releasing local F8 must not release remote Shift: {out:?}");
        assert!(input.key_held(Scancode::LShift as i32) && input.key_held(Scancode::W as i32));
        router.handle_key_down_op(Scancode::W, Mod::LSHIFTMOD, true, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert!(input.key_held(Scancode::LShift as i32));
        // Also verify a paired local modifier hold (Super_L) preserves unrelated remote Shift on release.
        router.handle_key_up_op(Scancode::W, false, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_up_op(Scancode::LShift, false, true, &mut input, &mut out, &mut |_| true);
        out.clear();
        ops.clear();
        let remote_with_super = [parse("Super+Tab"), parse("Super+Shift+W")];
        let lgui = Shortcut { mods: 0, key: Scancode::LGui };
        router.handle_key_down_op(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote_with_super, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Hold(lgui)]);
        router.handle_key_down_op(Scancode::LShift, Mod::LGUIMOD | Mod::LSHIFTMOD, false, false, &[], &remote_with_super, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::W, Mod::LGUIMOD | Mod::LSHIFTMOD, false, false, &[], &remote_with_super, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0x5b}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_press","key":0x57}),
        ]);
        out.clear();
        ops.clear();
        router.handle_key_up_op(Scancode::LGui, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Release { held: lgui, chord: lgui }]);
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0x5b})], "only Super may release, preserving remote Shift: {out:?}");
        assert!(input.key_held(Scancode::LShift as i32) && input.key_held(Scancode::W as i32));
        router.handle_key_up_op(Scancode::W, false, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_up_op(Scancode::LShift, false, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_release","key":0x5b}),
            json!({"action":"kbd_release","key":0x57}),
            json!({"action":"kbd_release","key":0xa0}),
        ]);
    }
    #[test] fn remapped_modifier_symbols_follow_active_keymap_while_keycode_modifiers_stay_physical() {
        use serde_json::json;
        fn swap_caps_and_lctrl(code: Scancode) -> i32 {
            match code {
                Scancode::CapsLock => us_keycode_for_scancode(Scancode::LCtrl),
                Scancode::LCtrl => us_keycode_for_scancode(Scancode::CapsLock),
                other => us_keycode_for_scancode(other),
            }
        }
        // Control_L symbol press bind vs physical code:37 (evdev 29 = physical LCtrl) press bind.
        let sym_binds: Value = serde_json::from_str(r#"[
          {"modmask":0,"key":"Control_L","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        for caps_keymod in [Mod::LCTRLMOD, Mod::NOMOD] {
            let mut input = super::super::input::Input::new(false);
            let mut router = ShortcutRouter::new();
            router.set_keymap(swap_caps_and_lctrl);
            router.local_binds = parse_hyprland_binds(&sym_binds);
            let mut out = Vec::new();
            let mut ops = Vec::new();
            router.handle_key_down_op(Scancode::CapsLock, caps_keymod, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
            router.handle_key_up_op(Scancode::CapsLock, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
            assert!(out.is_empty(), "caps_keymod={caps_keymod:?}: {out:?}");
            assert_eq!(ops, vec![ReplayOp::Tap(Shortcut { mods: 0, key: Scancode::LCtrl })]);
        }
        // Physical code:37 (evdev 29 = physical LCtrl) must NOT fire on remapped CapsLock,
        // and holding remapped CapsLock + C forwards Ctrl+C remotely without CapsLock transitions.
        let phys_binds: Value = serde_json::from_str(r#"[
          {"modmask":0,"key":"","keycode":37,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.set_keymap(swap_caps_and_lctrl);
        router.local_binds = parse_hyprland_binds(&phys_binds);
        let mut out = Vec::new();
        let mut ops = Vec::new();
        router.handle_key_down_op(Scancode::CapsLock, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert!(ops.is_empty() && out.is_empty());
        router.handle_key_down_op(Scancode::C, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::C, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::CapsLock, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert!(ops.is_empty());
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa2}),
            json!({"action":"kbd_press","key":0x43}),
            json!({"action":"kbd_release","key":0x43}),
            json!({"action":"kbd_release","key":0xa2}),
        ]);
        out.clear();
        // Physical LCtrl (mapped to CapsLock) still matches physical code:37.
        router.handle_key_down_op(Scancode::LCtrl, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::LCtrl, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert!(out.is_empty());
        assert_eq!(ops, vec![ReplayOp::Tap(Shortcut { mods: 0, key: Scancode::LCtrl })]);
    }
    #[test] fn unencodable_remote_whitelist_entries_are_rejected_and_do_not_swallow_local_binds() {
        let raw = serde_json::json!(["VolumeUp", "Super+Tab", "BrightnessDown"]);
        let (remote_parsed, remote_bad) = parse_remote_shortcut_list(&raw);
        assert_eq!(remote_parsed, vec![parse("Super+Tab")]);
        assert_eq!(remote_bad, 2);
        let (local_parsed, local_bad) = parse_shortcut_list(&raw);
        assert_eq!(local_parsed.len(), 3);
        assert_eq!(local_bad, 0);
        // Even if an unencodable shortcut is passed directly in `remote_list` (or F20 against a Mac host),
        // the router must replay the local binding rather than swallowing the key.
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":0,"key":"XF86AudioRaiseVolume","keycode":0,"release":false,"repeat":true,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":0,"key":"F20","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        let unencodable_remote = [parse("VolumeUp"), parse("F20")];
        assert!(router.should_replay_local(parse("VolumeUp"), false, &[], &unencodable_remote));
        router.handle_key_down(Scancode::VolumeUp, Mod::NOMOD, false, false, &[], &unencodable_remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::VolumeUp, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(out.is_empty());
        assert_eq!(replayed, vec![parse("VolumeUp")]);
        replayed.clear();
        input.set_mac(true);
        router.handle_key_down(Scancode::F20, Mod::NOMOD, false, false, &[], &unencodable_remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up(Scancode::F20, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(out.is_empty());
        assert_eq!(replayed, vec![parse("F20")]);
    }
    #[test] fn buffered_modifier_taps_preserve_original_press_order() {
        use serde_json::json;
        let local = [parse("Super+F")];
        // Alt↓ -> Shift↓ -> Shift↑ -> Alt↑ within MOD_WAIT must emit Alt↓ Shift↓ Shift↑ Alt↑.
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |_| true);
        assert!(out.is_empty());
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa4}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0xa0}),
            json!({"action":"kbd_release","key":0xa4}),
        ]);
        // Alt↓ -> Shift↓ -> Alt↑ -> W↓ must also press Alt before Shift and leave Shift held for W.
        out.clear();
        router.handle_key_down(Scancode::LAlt, Mod::LALTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LShift, Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::W, Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::W, true, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa4}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0xa4}),
            json!({"action":"kbd_press","key":0x57}),
            json!({"action":"kbd_release","key":0x57}),
            json!({"action":"kbd_release","key":0xa0}),
        ]);
        // Shift↓ -> Alt↓ -> Alt↑ -> W↓ must press Shift before the Alt tap.
        out.clear();
        router.handle_key_down(Scancode::LShift, Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::LAlt, Mod::LSHIFTMOD | Mod::LALTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LAlt, true, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_down(Scancode::W, Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::W, true, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LShift, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_press","key":0xa4}),
            json!({"action":"kbd_release","key":0xa4}),
            json!({"action":"kbd_press","key":0x57}),
            json!({"action":"kbd_release","key":0x57}),
            json!({"action":"kbd_release","key":0xa0}),
        ]);
    }
    #[test] fn swapped_ctrl_super_refocus_snapshot_and_shared_ctrl_symbol_preserve_holds() {
        use serde_json::json;
        fn swap_ctrl_and_super(code: Scancode) -> i32 {
            match code {
                Scancode::LCtrl => us_keycode_for_scancode(Scancode::LGui),
                Scancode::LGui => us_keycode_for_scancode(Scancode::LCtrl),
                other => us_keycode_for_scancode(other),
            }
        }
        let local = [parse("Super+F")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.set_keymap(swap_ctrl_and_super);
        let mut out = Vec::new();
        // Regain focus with physical LGui (mapped to Control_L -> LCTRLMOD) held, then press C.
        router.handle_key_down(Scancode::C, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::C, true, true, &mut input, &mut out, &mut |_| true);
        router.handle_key_up(Scancode::LGui, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa2}),
            json!({"action":"kbd_press","key":0x43}),
            json!({"action":"kbd_release","key":0x43}),
            json!({"action":"kbd_release","key":0xa2}),
        ]);
        // Both LCtrl and CapsLock mapped to Control_L (`ctrl:nocaps`): pressing CapsLock during an
        // active LCtrl drag must not drop LCtrl or emit Ctrl↑ while either key remains held.
        fn nocaps_keymap(code: Scancode) -> i32 {
            if code == Scancode::CapsLock { us_keycode_for_scancode(Scancode::LCtrl) } else { us_keycode_for_scancode(code) }
        }
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.set_keymap(nocaps_keymap);
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LCtrl, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.flush_before_pointer(&mut input, &mut out, true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa2})]);
        out.clear();
        router.handle_key_down(Scancode::CapsLock, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        assert!(out.is_empty() && input.key_held(Scancode::LCtrl as i32), "{out:?}");
        router.handle_key_up(Scancode::LCtrl, true, true, &mut input, &mut out, &mut |_| true);
        assert!(out.is_empty() && input.key_held(Scancode::LCtrl as i32), "CapsLock still holds Ctrl: {out:?}");
        router.handle_key_up(Scancode::CapsLock, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
        // Switching layout mid-hold still releases the latched modifier symbol cleanly.
        out.clear();
        router.handle_key_down(Scancode::CapsLock, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.flush_before_pointer(&mut input, &mut out, true);
        router.set_keymap(us_keycode_for_scancode);
        router.handle_key_up(Scancode::CapsLock, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0xa2}),
            json!({"action":"kbd_release","key":0xa2}),
        ]);
        // Full Ctrl/CapsLock swap (`ctrl:swapcaps`: LCtrl -> Caps_Lock, CapsLock -> Control_L):
        // holding physical LCtrl (non-modifier path) and physical CapsLock (routed Control_L)
        // keeps Ctrl held across releasing physical LCtrl until CapsLock also releases.
        fn swapcaps_keymap(code: Scancode) -> i32 {
            match code {
                Scancode::LCtrl => us_keycode_for_scancode(Scancode::CapsLock),
                Scancode::CapsLock => us_keycode_for_scancode(Scancode::LCtrl),
                other => us_keycode_for_scancode(other),
            }
        }
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.set_keymap(swapcaps_keymap);
        let mut out = Vec::new();
        router.handle_key_down(Scancode::LCtrl, Mod::NOMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa2})]);
        out.clear();
        router.handle_key_down(Scancode::CapsLock, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.flush_before_pointer(&mut input, &mut out, true);
        assert!(out.is_empty() && input.key_held(Scancode::LCtrl as i32), "{out:?}");
        router.handle_key_up(Scancode::LCtrl, true, true, &mut input, &mut out, &mut |_| true);
        assert!(out.is_empty() && input.key_held(Scancode::LCtrl as i32), "CapsLock still holds Ctrl: {out:?}");
        router.handle_key_up(Scancode::CapsLock, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
    }
    #[test] fn pending_release_only_bind_is_revalidated_after_submap_change() {
        let binds_json: Value = serde_json::from_str(r#"[
          {"modmask":0,"key":"F8","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":0,"key":"F9","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false,"dispatcher":"submap","arg":"resize"},
          {"modmask":0,"key":"F8","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"resize","submap_universal":false}
        ]"#).unwrap();
        let remote = [parse("Super+Tab")];
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.local_binds = parse_hyprland_binds(&binds_json);
        let mut out = Vec::new();
        let mut ops = Vec::new();
        router.handle_key_down_op(Scancode::F8, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_down_op(Scancode::F9, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::F9, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(router.active_submap, "resize");
        assert_eq!(ops, vec![ReplayOp::Tap(parse("F9"))]);
        router.handle_key_up_op(Scancode::F8, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops, vec![ReplayOp::Tap(parse("F9"))], "releasing F8 inside resize must not fire resize press bind");
        assert_eq!(router.active_submap, "resize");
        assert!(out.is_empty());
        // Paired Control_L press/release binds with CapsLock mapped to Control_L: flushing
        // CapsLock for a remote Ctrl-click before releasing CapsLock must still emit Ctrl↑.
        use serde_json::json;
        fn nocaps_keymap(code: Scancode) -> i32 {
            if code == Scancode::CapsLock { us_keycode_for_scancode(Scancode::LCtrl) } else { us_keycode_for_scancode(code) }
        }
        let mod_binds_json: Value = serde_json::from_str(r#"[
          {"modmask":0,"key":"Control_L","keycode":0,"release":false,"repeat":false,"mouse":false,"submap":"","submap_universal":false},
          {"modmask":0,"key":"Control_L","keycode":0,"release":true,"repeat":false,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.set_keymap(nocaps_keymap);
        router.local_binds = parse_hyprland_binds(&mod_binds_json);
        let mut out = Vec::new();
        let mut ops = Vec::new();
        router.handle_key_down_op(Scancode::CapsLock, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.flush_before_pointer(&mut input, &mut out, false);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa2})]);
        assert!(input.key_held(Scancode::LCtrl as i32));
        out.clear();
        router.handle_key_up_op(Scancode::CapsLock, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
        assert!(!input.key_held(Scancode::LCtrl as i32) && !input.key_held(Scancode::CapsLock as i32));
        assert!(!router.needs_pointer_flush(&input, false));
        // Refocus while holding CapsLock (Control_L -> synthetic owner), tap C, then hold LCtrl,
        // flush before pointer, and release only CapsLock: physical LCtrl must stay held.
        let local = [parse("Super+F")];
        for release_caps_first in [true, false] {
            let mut input = super::super::input::Input::new(false);
            let mut router = ShortcutRouter::new();
            router.set_keymap(nocaps_keymap);
            let mut out = Vec::new();
            router.handle_key_down(Scancode::C, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
            router.handle_key_up(Scancode::C, true, true, &mut input, &mut out, &mut |_| true);
            assert_eq!(out, vec![
                json!({"action":"kbd_press","key":0xa2}),
                json!({"action":"kbd_press","key":0x43}),
                json!({"action":"kbd_release","key":0x43}),
            ]);
            out.clear();
            router.handle_key_down(Scancode::LCtrl, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
            router.flush_before_pointer(&mut input, &mut out, true);
            assert!(out.is_empty() && input.key_held(Scancode::LCtrl as i32));
            if release_caps_first {
                router.handle_key_up(Scancode::CapsLock, true, true, &mut input, &mut out, &mut |_| true);
                assert!(out.is_empty() && input.key_held(Scancode::LCtrl as i32), "LCtrl still owns Ctrl: {out:?}");
                router.handle_key_up(Scancode::LCtrl, true, true, &mut input, &mut out, &mut |_| true);
            } else {
                router.handle_key_up(Scancode::LCtrl, true, true, &mut input, &mut out, &mut |_| true);
                assert!(out.is_empty() && input.key_held(Scancode::LCtrl as i32), "CapsLock still owns Ctrl: {out:?}");
                router.handle_key_up(Scancode::CapsLock, true, true, &mut input, &mut out, &mut |_| true);
            }
            assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
            assert!(!input.key_held(Scancode::LCtrl as i32));
        }
        // Swap CapsLock->Control_L and LCtrl->Escape: synthetic Ctrl from refocused CapsLock
        // must neither block binde repeats on physical LCtrl nor be stolen on LCtrl KeyUp.
        fn swap_ctrl_esc(code: Scancode) -> i32 {
            match code {
                Scancode::CapsLock => us_keycode_for_scancode(Scancode::LCtrl),
                Scancode::LCtrl => us_keycode_for_scancode(Scancode::Escape),
                _ => us_keycode_for_scancode(code),
            }
        }
        let binde_json: Value = serde_json::from_str(r#"[
          {"modmask":4,"key":"Escape","keycode":0,"release":false,"repeat":true,"mouse":false,"submap":"","submap_universal":false}
        ]"#).unwrap();
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.set_keymap(swap_ctrl_esc);
        router.local_binds = parse_hyprland_binds(&binde_json);
        let mut out = Vec::new();
        let mut ops = Vec::new();
        router.handle_key_down_op(Scancode::C, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        router.handle_key_up_op(Scancode::C, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        out.clear();
        router.handle_key_down_op(Scancode::LCtrl, Mod::LCTRLMOD, false, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
        out.clear();
        router.flush_before_pointer(&mut input, &mut out, false);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa2})]);
        out.clear();
        ops.clear();
        router.handle_key_down_op(Scancode::LCtrl, Mod::LCTRLMOD, true, false, &[], &remote, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(ops.len(), 1, "binde repeat on remapped LCtrl must still fire");
        out.clear();
        router.flush_before_pointer(&mut input, &mut out, false);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa2})]);
        out.clear();
        router.handle_key_up_op(Scancode::LCtrl, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert!(out.is_empty() && input.modifier_held(Scancode::LCtrl as i32), "CapsLock synthetic Ctrl must stay held: {out:?}");
        router.handle_key_up_op(Scancode::CapsLock, false, true, &mut input, &mut out, &mut |op| { ops.push(op); true });
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
        // Activating routing while both CapsLock (Control_L) and LCtrl are physically held
        // preserves independent per-key ownership across either release order.
        for release_caps_first in [true, false] {
            let mut input = super::super::input::Input::new(false);
            let _ = input.key_mapped(Scancode::CapsLock as i32, Scancode::LCtrl as i32, true);
            let _ = input.key_mapped(Scancode::LCtrl as i32, Scancode::LCtrl as i32, true);
            let mut router = ShortcutRouter::new();
            router.set_keymap(nocaps_keymap);
            let mut out = Vec::new();
            router.activate_from_physical_state(&[Scancode::CapsLock, Scancode::LCtrl], Mod::LCTRLMOD, &mut input, &mut out);
            assert!(out.is_empty());
            let (first, second) = if release_caps_first { (Scancode::CapsLock, Scancode::LCtrl) } else { (Scancode::LCtrl, Scancode::CapsLock) };
            router.handle_key_up(first, true, true, &mut input, &mut out, &mut |_| true);
            assert!(out.is_empty() && input.modifier_held(Scancode::LCtrl as i32));
            router.handle_key_up(second, true, true, &mut input, &mut out, &mut |_| true);
            assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
            assert!(!input.modifier_held(Scancode::LCtrl as i32));
        }
        // Regain focus while both CapsLock (Control_L) and LCtrl are already held: releasing
        // CapsLock first with LCTRLMOD still active must keep the inherited Ctrl hold alive.
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.set_keymap(nocaps_keymap);
        let mut out = Vec::new();
        router.handle_key_down(Scancode::C, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
        router.handle_key_up_with_mod(Scancode::C, Mod::LCTRLMOD, true, true, &mut input, &mut out, &mut |_| true);
        out.clear();
        router.handle_key_up_with_mod(Scancode::CapsLock, Mod::LCTRLMOD, true, true, &mut input, &mut out, &mut |_| true);
        assert!(out.is_empty() && input.modifier_held(Scancode::LCtrl as i32), "LCtrl still holds inherited Ctrl: {out:?}");
        router.handle_key_up_with_mod(Scancode::LCtrl, Mod::NOMOD, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
        // Releasing one pre-held Ctrl key before any keydown still seeds the remaining Ctrl for pointer flush.
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        router.set_keymap(nocaps_keymap);
        let mut out = Vec::new();
        router.handle_key_up_with_mod(Scancode::CapsLock, Mod::LCTRLMOD, true, true, &mut input, &mut out, &mut |_| true);
        assert!(out.is_empty() && router.needs_pointer_flush(&input, true));
        router.flush_before_pointer(&mut input, &mut out, true);
        assert_eq!(out, vec![json!({"action":"kbd_press","key":0xa2})]);
        out.clear();
        router.handle_key_up_with_mod(Scancode::LCtrl, Mod::NOMOD, true, true, &mut input, &mut out, &mut |_| true);
        assert_eq!(out, vec![json!({"action":"kbd_release","key":0xa2})]);
        // Buffered modifier taps under an unforwarded held modifier preserve physical release order (FIFO vs LIFO).
        for fifo in [true, false] {
            let mut input = super::super::input::Input::new(false);
            let mut router = ShortcutRouter::new();
            let mut out = Vec::new();
            router.handle_key_down(Scancode::LCtrl, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
            router.handle_key_down(Scancode::LAlt, Mod::LCTRLMOD | Mod::LALTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
            router.handle_key_down(Scancode::LShift, Mod::LCTRLMOD | Mod::LALTMOD | Mod::LSHIFTMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
            if fifo {
                router.handle_key_up_with_mod(Scancode::LAlt, Mod::LCTRLMOD | Mod::LSHIFTMOD, true, true, &mut input, &mut out, &mut |_| true);
                router.handle_key_up_with_mod(Scancode::LShift, Mod::LCTRLMOD, true, true, &mut input, &mut out, &mut |_| true);
            } else {
                router.handle_key_up_with_mod(Scancode::LShift, Mod::LCTRLMOD | Mod::LALTMOD, true, true, &mut input, &mut out, &mut |_| true);
                router.handle_key_up_with_mod(Scancode::LAlt, Mod::LCTRLMOD, true, true, &mut input, &mut out, &mut |_| true);
            }
            assert!(out.is_empty());
            router.handle_key_down(Scancode::A, Mod::LCTRLMOD, false, true, &local, &[], &mut input, &mut out, &mut |_| true);
            let (r1, r2) = if fifo { (0xa4, 0xa0) } else { (0xa0, 0xa4) };
            assert_eq!(out, vec![
                json!({"action":"kbd_press","key":0xa2}),
                json!({"action":"kbd_press","key":0xa4}),
                json!({"action":"kbd_press","key":0xa0}),
                json!({"action":"kbd_release","key":r1}),
                json!({"action":"kbd_release","key":r2}),
                json!({"action":"kbd_press","key":0x41}),
            ]);
        }
        // Local-first with remote whitelist: releasing an already-forwarded key before MOD_WAIT
        // flushes remotely destined buffered modifiers so overlap (W↓ Shift↓ W↑ Shift↑) is kept,
        // while a local Super tap across W↑ stays local.
        let mut input = super::super::input::Input::new(false);
        let mut router = ShortcutRouter::new();
        let mut out = Vec::new();
        let mut replayed = Vec::new();
        router.handle_key_down(Scancode::W, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::LShift, Mod::LSHIFTMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up_with_mod(Scancode::W, Mod::LSHIFTMOD, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up_with_mod(Scancode::LShift, Mod::NOMOD, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert!(replayed.is_empty());
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0x57}),
            json!({"action":"kbd_press","key":0xa0}),
            json!({"action":"kbd_release","key":0x57}),
            json!({"action":"kbd_release","key":0xa0}),
        ]);
        out.clear();
        router.handle_key_down(Scancode::W, Mod::NOMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_down(Scancode::LGui, Mod::LGUIMOD, false, false, &[], &remote, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up_with_mod(Scancode::W, Mod::LGUIMOD, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        router.handle_key_up_with_mod(Scancode::LGui, Mod::NOMOD, false, true, &mut input, &mut out, &mut |c| { replayed.push(c); true });
        assert_eq!(out, vec![
            json!({"action":"kbd_press","key":0x57}),
            json!({"action":"kbd_release","key":0x57}),
        ]);
        assert_eq!(replayed, vec![Shortcut { mods: 0, key: Scancode::LGui }]);
    }
}

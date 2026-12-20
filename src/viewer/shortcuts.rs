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
        let mut mask = 0;
        if self.mods & MOD_SHIFT != 0 { mask |= 1; }
        if self.mods & MOD_CTRL != 0 { mask |= 4; }
        if self.mods & MOD_ALT != 0 { mask |= 8; }
        if self.mods & MOD_SUPER != 0 { mask |= 64; }
        mask
    }
    pub fn evdev_key(self) -> Option<u32> { scancode_to_evdev(self.key).map(u32::from) }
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
        Scancode::Backslash => 43, Scancode::Semicolon => 39, Scancode::Apostrophe => 40,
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

/// Whether a queued keydown was produced by our own virtual-keyboard replay rather than the
/// physical keyboard. Replay injects only left-side modifiers and the exact chord modifiers.
pub fn is_replay_generated_key(chord: Shortcut, code: Scancode, keymod: Mod) -> bool {
    let mods = mods_from_sdl(keymod);
    if code == chord.key {
        let self_bit = modifier_bit(code).unwrap_or(0);
        return mods == chord.mods || mods == (chord.mods | self_bit);
    }
    if let Some(bit) = modifier_bit(code) {
        return chord.mods & bit != 0 && mods & bit != 0 &&
            matches!(code, Scancode::LCtrl | Scancode::LAlt | Scancode::LShift | Scancode::LGui);
    }
    false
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
    let Some(items) = value.as_array() else { return (Vec::new(), usize::from(!value.is_null())); };
    let mut out = Vec::new();
    let mut invalid = 0;
    for item in items {
        match item.as_str().and_then(Shortcut::parse) {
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

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LocalBind {
    pub shortcut: Option<Shortcut>,
    pub catch_all: bool,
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

/// Parse `hyprctl binds -j` without logging keys, preserving per-submap bindings and transitions.
pub fn parse_hyprland_binds(value: &Value) -> Vec<LocalBind> {
    let Some(items) = value.as_array() else { return Vec::new(); };
    let mut out: Vec<LocalBind> = Vec::new();
    for item in items {
        if truthy(&item["mouse"]) { continue; }
        let submap = normalize_hyprland_submap(item["submap"].as_str().unwrap_or(""));
        let universal = truthy(&item["submap_universal"]);
        let catch_all = truthy(&item["catch_all"]);
        let target_submap = item["dispatcher"].as_str()
            .filter(|d| d.trim().eq_ignore_ascii_case("submap"))
            .map(|_| normalize_hyprland_submap(item["arg"].as_str().unwrap_or("")));
        let shortcut = if catch_all {
            None
        } else {
            let mask = item["modmask"].as_u64().unwrap_or(0);
            if mask & !((1 << 0) | (1 << 2) | (1 << 3) | (1 << 6)) != 0 { continue; }
            let mut mods = 0u8;
            if mask & (1 << 0) != 0 { mods |= MOD_SHIFT; }
            if mask & (1 << 2) != 0 { mods |= MOD_CTRL; }
            if mask & (1 << 3) != 0 { mods |= MOD_ALT; }
            if mask & (1 << 6) != 0 { mods |= MOD_SUPER; }
            let key = item["key"].as_str().filter(|k| !k.is_empty()).and_then(key_from_token)
                .or_else(|| {
                    let keycode = item["keycode"].as_u64()?;
                    let evdev = keycode.checked_sub(8)?;
                    KEYS.iter().find_map(|(_, code)| {
                        (scancode_to_evdev(*code) == Some(evdev as u16)).then_some(*code)
                    })
                });
            let Some(key) = key else { continue; };
            if is_modifier_scancode(key) { continue; }
            Some(Shortcut { mods, key })
        };
        if let Some(existing) = out.iter_mut().find(|b| {
            b.shortcut == shortcut && b.catch_all == catch_all && b.submap == submap && b.universal == universal
        }) {
            if target_submap.is_some() { existing.target_submap = target_submap; }
        } else {
            out.push(LocalBind { shortcut, catch_all, submap, universal, target_submap });
        }
    }
    out
}

/// Default/universal shortcuts from `hyprctl binds -j`.
pub fn hyprland_binds_from_json(value: &Value) -> Vec<Shortcut> {
    let mut out = Vec::new();
    for bind in parse_hyprland_binds(value) {
        if bind.submap.is_empty() || bind.universal {
            if let Some(shortcut) = bind.shortcut {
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

#[cfg(target_os = "linux")]
extern "C" {
    fn uu_viewer_keyboard_replay(mods: u32, key: u32) -> i32;
}
pub fn replay_local(shortcut: Shortcut) -> bool {
    let Some(key) = shortcut.evdev_key() else { return false; };
    #[cfg(target_os = "linux")]
    {
        // SAFETY: the C helper only reads the plain values and dynamically loads Wayland.
        unsafe { uu_viewer_keyboard_replay(shortcut.xkb_modmask(), key) != 0 }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = key;
        false
    }
}

const MOD_WAIT: Duration = Duration::from_millis(200);

#[derive(Clone, Copy)]
struct HeldMod { scan: Scancode, forward: bool, used: bool, since: Instant }

/// Keyboard chord router used while a shortcuts inhibitor is active.
pub struct ShortcutRouter {
    held: Vec<HeldMod>,
    tap_mods: Vec<Scancode>,
    input_generation: u64,
    pub local_binds: Vec<LocalBind>,
    pub active_submap: String,
    pub binds_loaded: bool,
    hyprland_live: bool,
}

impl ShortcutRouter {
    pub fn new() -> Self {
        Self { held: Vec::new(), tap_mods: Vec::new(), input_generation: 0,
            local_binds: Vec::new(), active_submap: String::new(), binds_loaded: false, hyprland_live: false }
    }
    pub fn reset(&mut self) {
        self.held.clear(); self.tap_mods.clear();
    }
    fn reconcile_input(&mut self, input: &super::input::Input) {
        let generation = input.generation();
        if generation != self.input_generation {
            self.input_generation = generation;
            for held in &mut self.held { held.forward = false; }
            self.tap_mods.clear();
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
    fn bind_is_active(&self, bind: &LocalBind) -> bool {
        bind.universal || bind.submap == self.active_submap
    }
    pub fn matches_local_bind(&self, chord: Shortcut) -> bool {
        self.local_binds.iter().any(|b| self.bind_is_active(b) && (b.catch_all || b.shortcut == Some(chord)))
    }
    fn apply_local_bind_submap(&mut self, chord: Shortcut) {
        let exact = self.local_binds.iter()
            .find(|b| self.bind_is_active(b) && !b.catch_all && b.shortcut == Some(chord));
        let matched = exact.or_else(|| {
            self.local_binds.iter().find(|b| self.bind_is_active(b) && b.catch_all)
        });
        if let Some(target) = matched.and_then(|b| b.target_submap.clone()) {
            self.active_submap = target;
        }
    }
    fn mark_used(&mut self) {
        for held in &mut self.held { held.used = true; }
        self.tap_mods.clear();
    }
    /// Reconcile physical modifier state from the event snapshot; handles modifiers held before
    /// focus or across chords whose keydown was consumed by the viewer UI.
    fn sync_modifiers(&mut self, keymod: Mod, input: &mut super::input::Input, out: &mut Vec<Value>) {
        let flags = [
            (Scancode::LCtrl, Mod::LCTRLMOD), (Scancode::RCtrl, Mod::RCTRLMOD),
            (Scancode::LAlt, Mod::LALTMOD), (Scancode::RAlt, Mod::RALTMOD),
            (Scancode::LShift, Mod::LSHIFTMOD), (Scancode::RShift, Mod::RSHIFTMOD),
            (Scancode::LGui, Mod::LGUIMOD), (Scancode::RGui, Mod::RGUIMOD),
        ];
        for (scan, flag) in flags {
            let want = keymod.intersects(flag);
            let found = self.held.iter().position(|h| h.scan == scan);
            if want {
                if found.is_none() {
                    self.held.push(HeldMod { scan, forward: false, used: true, since: Instant::now() });
                }
            } else if let Some(index) = found {
                let held = self.held.remove(index);
                if held.forward { if let Some(m) = input.key(scan as i32, false) { out.push(m); } }
            }
        }
        if self.held.is_empty() { self.tap_mods.clear(); }
    }
    fn emit_remote_taps(&self, taps: &[Scancode], remote_first: bool, super_active: bool,
                        input: &mut super::input::Input, out: &mut Vec<Value>) {
        if taps.is_empty() { return; }
        if !remote_first && (super_active || self.held.iter().any(|h| modifier_bit(h.scan) == Some(MOD_SUPER))) {
            return;
        }
        let mut batch = Vec::with_capacity(taps.len());
        for &scan in taps {
            if !remote_first && modifier_bit(scan) == Some(MOD_SUPER) { continue; }
            if self.held.iter().any(|h| h.scan == scan && h.forward) { continue; }
            if batch.contains(&scan) {
                for prev in batch.drain(..).rev() {
                    if let Some(message) = input.key(prev as i32, false) { out.push(message); }
                }
            }
            if let Some(message) = input.key(scan as i32, true) { out.push(message); }
            batch.push(scan);
        }
        for prev in batch.into_iter().rev() {
            if let Some(message) = input.key(prev as i32, false) { out.push(message); }
        }
    }
    fn flush_modifiers(&mut self, input: &mut super::input::Input, out: &mut Vec<Value>,
                       remote_first: bool, only_unused: bool, skip_super: bool) {
        let taps = std::mem::take(&mut self.tap_mods);
        for pass in 0..2 {
            for held in &mut self.held {
                if held.forward || (only_unused && held.used) { continue; }
                if skip_super && modifier_bit(held.scan) == Some(MOD_SUPER) { continue; }
                if pass == 0 && taps.contains(&held.scan) { continue; }
                if let Some(message) = input.key(held.scan as i32, true) { out.push(message); }
                held.forward = true;
                held.used = true;
            }
            if pass == 0 {
                self.emit_remote_taps(&taps, remote_first, false, input, out);
            }
        }
    }
    pub fn flush_expired(&mut self, input: &mut super::input::Input, out: &mut Vec<Value>, remote_first: bool) {
        self.reconcile_input(input);
        if !remote_first && (self.held.iter().any(|h| modifier_bit(h.scan) == Some(MOD_SUPER))
            || self.tap_mods.iter().any(|s| modifier_bit(*s) == Some(MOD_SUPER))) {
            return;
        }
        let now = Instant::now();
        let skip_super = !remote_first;
        let mut has_pending = false;
        let all_expired = self.held.iter()
            .filter(|h| !h.forward && !h.used && !(skip_super && modifier_bit(h.scan) == Some(MOD_SUPER)))
            .all(|h| { has_pending = true; now.duration_since(h.since) >= MOD_WAIT });
        if has_pending && all_expired {
            self.flush_modifiers(input, out, remote_first, true, skip_super);
        }
    }
    pub fn needs_pointer_flush(&self, input: &super::input::Input, remote_first: bool) -> bool {
        if input.generation() != self.input_generation && (!self.held.is_empty() || !self.tap_mods.is_empty()) {
            return true;
        }
        let skip_super = !remote_first;
        self.held.iter().any(|h| !h.forward && !(skip_super && modifier_bit(h.scan) == Some(MOD_SUPER)))
            || !self.tap_mods.is_empty()
    }
    pub fn flush_before_pointer(&mut self, input: &mut super::input::Input, out: &mut Vec<Value>, remote_first: bool) {
        self.reconcile_input(input);
        self.flush_modifiers(input, out, remote_first, false, !remote_first);
    }
    pub fn cancel_modifiers(&mut self, input: &mut super::input::Input, out: &mut Vec<Value>) {
        self.reconcile_input(input);
        out.extend(input.release_modifiers());
        for held in &mut self.held { held.forward = false; held.used = true; }
        self.tap_mods.clear();
    }
    pub fn should_replay_local(&self, chord: Shortcut, remote_first: bool,
                              local_list: &[Shortcut], remote_list: &[Shortcut]) -> bool {
        if remote_first {
            local_list.contains(&chord)
        } else {
            !remote_list.contains(&chord) &&
                (is_official_system_chord(chord) || self.matches_local_bind(chord))
        }
    }
    pub fn handle_key_down(&mut self, code: Scancode, keymod: Mod, repeat: bool, remote_first: bool,
                           local_list: &[Shortcut], remote_list: &[Shortcut],
                           input: &mut super::input::Input, out: &mut Vec<Value>,
                           replay: &mut dyn FnMut(Shortcut) -> bool) {
        self.reconcile_input(input);
        if is_modifier_scancode(code) {
            if repeat { return; }
            if !self.held.iter().any(|h| h.scan == code) {
                if !self.tap_mods.is_empty() {
                    self.flush_modifiers(input, out, remote_first, false, !remote_first);
                }
                self.held.push(HeldMod { scan: code, forward: false, used: false, since: Instant::now() });
            }
            return;
        }
        let Some(chord) = Shortcut::from_event(code, keymod) else { return; };
        if !remote_first { self.refresh_active_submap_fast(); }
        if repeat {
            if self.should_replay_local(chord, remote_first, local_list, remote_list) {
                self.cancel_modifiers(input, out);
                let ok = replay(chord);
                if ok && !remote_first { self.apply_local_bind_submap(chord); }
                log::debug!("Local shortcut repeat replay: ok={}", ok);
            }
            return;
        }
        self.sync_modifiers(keymod, input, out);
        if self.should_replay_local(chord, remote_first, local_list, remote_list) {
            self.mark_used();
            self.cancel_modifiers(input, out);
            let ok = replay(chord);
            if ok && !remote_first { self.apply_local_bind_submap(chord); }
            log::debug!("Local shortcut replay: ok={}", ok);
        } else {
            self.flush_modifiers(input, out, remote_first, false, false);
            self.mark_used();
            if let Some(message) = input.key(code as i32, true) { out.push(message); }
        }
    }
    pub fn handle_key_up(&mut self, code: Scancode, remote_first: bool, allow_tap: bool,
                         input: &mut super::input::Input, out: &mut Vec<Value>,
                         replay: &mut dyn FnMut(Shortcut) -> bool) {
        self.reconcile_input(input);
        if is_modifier_scancode(code) {
            let Some(index) = self.held.iter().position(|h| h.scan == code) else {
                // A modifier may have been forwarded before exception routing became active.
                if let Some(message) = input.key(code as i32, false) { out.push(message); }
                return;
            };
            let held = self.held.remove(index);
            if held.forward {
                let taps = std::mem::take(&mut self.tap_mods);
                let super_active = modifier_bit(code) == Some(MOD_SUPER);
                if allow_tap {
                    if remote_first || (!super_active && !self.held.iter().any(|h| modifier_bit(h.scan) == Some(MOD_SUPER))) {
                        self.tap_mods = taps;
                        self.flush_modifiers(input, out, remote_first, true, !remote_first);
                    } else {
                        self.emit_remote_taps(&taps, remote_first, super_active, input, out);
                    }
                }
                if !remote_first && super_active {
                    for h in &mut self.held { if !h.forward { h.used = true; } }
                }
                if let Some(message) = input.key(code as i32, false) { out.push(message); }
            } else if !held.used {
                self.tap_mods.push(code);
            } else {
                self.tap_mods.clear();
                if !remote_first && modifier_bit(code) == Some(MOD_SUPER) {
                    for h in &mut self.held { if !h.forward { h.used = true; } }
                }
            }
            if self.held.is_empty() {
                let taps = std::mem::take(&mut self.tap_mods);
                if !taps.is_empty() && allow_tap {
                    if !remote_first && taps.iter().any(|s| modifier_bit(*s) == Some(MOD_SUPER)) {
                        if let Some(chord) = modifier_tap_shortcut(&taps) {
                            let ok = replay(chord);
                            log::debug!("Local modifier replay: ok={}", ok);
                        }
                    } else {
                        self.emit_remote_taps(&taps, remote_first, false, input, out);
                    }
                }
            }
            return;
        }
        if let Some(message) = input.key(code as i32, false) { out.push(message); }
    }
    pub fn on_consumed_key(&mut self, code: Scancode, down: bool, input: &mut super::input::Input,
                           out: &mut Vec<Value>) {
        if down {
            self.cancel_modifiers(input, out);
        } else {
            let mut replay = |_| false;
            self.handle_key_up(code, true, false, input, out, &mut replay);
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
            json!({"action":"kbd_release","key":0xa0}),
            json!({"action":"kbd_release","key":0xa4}),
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
          {"modmask":0,"key":"right","keycode":0,"mouse":false,"submap":"resize","submap_universal":false,"dispatcher":"resizeactive","arg":"10 0"},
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
}

//! Viewer shortcut exception preferences (`viewer.json`), validation, GDK key capture mapping,
//! and built-in preset templates. Independent of SDL so the GTK launcher and standalone
//! configurator build with `native-viewer` alone; never log chord names or key events.
use serde_json::{json, Map, Value};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub const MOD_CTRL: u8 = 1;
pub const MOD_ALT: u8 = 2;
pub const MOD_SHIFT: u8 = 4;
pub const MOD_SUPER: u8 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KeyDef {
    pub name: &'static str,
    pub usb_scan: i32,
    pub evdev: u16,
}

/// Canonical key table matching `shortcuts::KEYS` (USB HID scancode + Linux evdev keycode).
pub const KEY_TABLE: &[KeyDef] = &[
    KeyDef { name: "A", usb_scan: 4, evdev: 30 },
    KeyDef { name: "B", usb_scan: 5, evdev: 48 },
    KeyDef { name: "C", usb_scan: 6, evdev: 46 },
    KeyDef { name: "D", usb_scan: 7, evdev: 32 },
    KeyDef { name: "E", usb_scan: 8, evdev: 18 },
    KeyDef { name: "F", usb_scan: 9, evdev: 33 },
    KeyDef { name: "G", usb_scan: 10, evdev: 34 },
    KeyDef { name: "H", usb_scan: 11, evdev: 35 },
    KeyDef { name: "I", usb_scan: 12, evdev: 23 },
    KeyDef { name: "J", usb_scan: 13, evdev: 36 },
    KeyDef { name: "K", usb_scan: 14, evdev: 37 },
    KeyDef { name: "L", usb_scan: 15, evdev: 38 },
    KeyDef { name: "M", usb_scan: 16, evdev: 50 },
    KeyDef { name: "N", usb_scan: 17, evdev: 49 },
    KeyDef { name: "O", usb_scan: 18, evdev: 24 },
    KeyDef { name: "P", usb_scan: 19, evdev: 25 },
    KeyDef { name: "Q", usb_scan: 20, evdev: 16 },
    KeyDef { name: "R", usb_scan: 21, evdev: 19 },
    KeyDef { name: "S", usb_scan: 22, evdev: 31 },
    KeyDef { name: "T", usb_scan: 23, evdev: 20 },
    KeyDef { name: "U", usb_scan: 24, evdev: 22 },
    KeyDef { name: "V", usb_scan: 25, evdev: 47 },
    KeyDef { name: "W", usb_scan: 26, evdev: 17 },
    KeyDef { name: "X", usb_scan: 27, evdev: 45 },
    KeyDef { name: "Y", usb_scan: 28, evdev: 21 },
    KeyDef { name: "Z", usb_scan: 29, evdev: 44 },
    KeyDef { name: "0", usb_scan: 39, evdev: 11 },
    KeyDef { name: "1", usb_scan: 30, evdev: 2 },
    KeyDef { name: "2", usb_scan: 31, evdev: 3 },
    KeyDef { name: "3", usb_scan: 32, evdev: 4 },
    KeyDef { name: "4", usb_scan: 33, evdev: 5 },
    KeyDef { name: "5", usb_scan: 34, evdev: 6 },
    KeyDef { name: "6", usb_scan: 35, evdev: 7 },
    KeyDef { name: "7", usb_scan: 36, evdev: 8 },
    KeyDef { name: "8", usb_scan: 37, evdev: 9 },
    KeyDef { name: "9", usb_scan: 38, evdev: 10 },
    KeyDef { name: "F1", usb_scan: 58, evdev: 59 },
    KeyDef { name: "F2", usb_scan: 59, evdev: 60 },
    KeyDef { name: "F3", usb_scan: 60, evdev: 61 },
    KeyDef { name: "F4", usb_scan: 61, evdev: 62 },
    KeyDef { name: "F5", usb_scan: 62, evdev: 63 },
    KeyDef { name: "F6", usb_scan: 63, evdev: 64 },
    KeyDef { name: "F7", usb_scan: 64, evdev: 65 },
    KeyDef { name: "F8", usb_scan: 65, evdev: 66 },
    KeyDef { name: "F9", usb_scan: 66, evdev: 67 },
    KeyDef { name: "F10", usb_scan: 67, evdev: 68 },
    KeyDef { name: "F11", usb_scan: 68, evdev: 87 },
    KeyDef { name: "F12", usb_scan: 69, evdev: 88 },
    KeyDef { name: "F13", usb_scan: 104, evdev: 183 },
    KeyDef { name: "F14", usb_scan: 105, evdev: 184 },
    KeyDef { name: "F15", usb_scan: 106, evdev: 185 },
    KeyDef { name: "F16", usb_scan: 107, evdev: 186 },
    KeyDef { name: "F17", usb_scan: 108, evdev: 187 },
    KeyDef { name: "F18", usb_scan: 109, evdev: 188 },
    KeyDef { name: "F19", usb_scan: 110, evdev: 189 },
    KeyDef { name: "F20", usb_scan: 111, evdev: 190 },
    KeyDef { name: "F21", usb_scan: 112, evdev: 191 },
    KeyDef { name: "F22", usb_scan: 113, evdev: 192 },
    KeyDef { name: "F23", usb_scan: 114, evdev: 193 },
    KeyDef { name: "F24", usb_scan: 115, evdev: 194 },
    KeyDef { name: "Return", usb_scan: 40, evdev: 28 },
    KeyDef { name: "Escape", usb_scan: 41, evdev: 1 },
    KeyDef { name: "Backspace", usb_scan: 42, evdev: 14 },
    KeyDef { name: "Tab", usb_scan: 43, evdev: 15 },
    KeyDef { name: "Space", usb_scan: 44, evdev: 57 },
    KeyDef { name: "Minus", usb_scan: 45, evdev: 12 },
    KeyDef { name: "Equals", usb_scan: 46, evdev: 13 },
    KeyDef { name: "LeftBracket", usb_scan: 47, evdev: 26 },
    KeyDef { name: "RightBracket", usb_scan: 48, evdev: 27 },
    KeyDef { name: "Backslash", usb_scan: 49, evdev: 43 },
    KeyDef { name: "NonUsHash", usb_scan: 50, evdev: 43 },
    KeyDef { name: "NonUsBackslash", usb_scan: 100, evdev: 86 },
    KeyDef { name: "Semicolon", usb_scan: 51, evdev: 39 },
    KeyDef { name: "Apostrophe", usb_scan: 52, evdev: 40 },
    KeyDef { name: "Grave", usb_scan: 53, evdev: 41 },
    KeyDef { name: "Comma", usb_scan: 54, evdev: 51 },
    KeyDef { name: "Period", usb_scan: 55, evdev: 52 },
    KeyDef { name: "Slash", usb_scan: 56, evdev: 53 },
    KeyDef { name: "CapsLock", usb_scan: 57, evdev: 58 },
    KeyDef { name: "PrintScreen", usb_scan: 70, evdev: 99 },
    KeyDef { name: "ScrollLock", usb_scan: 71, evdev: 70 },
    KeyDef { name: "Pause", usb_scan: 72, evdev: 119 },
    KeyDef { name: "Insert", usb_scan: 73, evdev: 110 },
    KeyDef { name: "Home", usb_scan: 74, evdev: 102 },
    KeyDef { name: "PageUp", usb_scan: 75, evdev: 104 },
    KeyDef { name: "Delete", usb_scan: 76, evdev: 111 },
    KeyDef { name: "End", usb_scan: 77, evdev: 107 },
    KeyDef { name: "PageDown", usb_scan: 78, evdev: 109 },
    KeyDef { name: "Up", usb_scan: 82, evdev: 103 },
    KeyDef { name: "Down", usb_scan: 81, evdev: 108 },
    KeyDef { name: "Left", usb_scan: 80, evdev: 105 },
    KeyDef { name: "Right", usb_scan: 79, evdev: 106 },
    KeyDef { name: "NumLockClear", usb_scan: 83, evdev: 69 },
    KeyDef { name: "KpDivide", usb_scan: 84, evdev: 98 },
    KeyDef { name: "KpMultiply", usb_scan: 85, evdev: 55 },
    KeyDef { name: "KpMinus", usb_scan: 86, evdev: 74 },
    KeyDef { name: "KpPlus", usb_scan: 87, evdev: 78 },
    KeyDef { name: "KpEnter", usb_scan: 88, evdev: 96 },
    KeyDef { name: "Kp0", usb_scan: 98, evdev: 82 },
    KeyDef { name: "Kp1", usb_scan: 89, evdev: 79 },
    KeyDef { name: "Kp2", usb_scan: 90, evdev: 80 },
    KeyDef { name: "Kp3", usb_scan: 91, evdev: 81 },
    KeyDef { name: "Kp4", usb_scan: 92, evdev: 75 },
    KeyDef { name: "Kp5", usb_scan: 93, evdev: 76 },
    KeyDef { name: "Kp6", usb_scan: 94, evdev: 77 },
    KeyDef { name: "Kp7", usb_scan: 95, evdev: 71 },
    KeyDef { name: "Kp8", usb_scan: 96, evdev: 72 },
    KeyDef { name: "Kp9", usb_scan: 97, evdev: 73 },
    KeyDef { name: "KpPeriod", usb_scan: 99, evdev: 83 },
    KeyDef { name: "Application", usb_scan: 101, evdev: 127 },
    KeyDef { name: "Menu", usb_scan: 118, evdev: 139 },
    KeyDef { name: "Mute", usb_scan: 127, evdev: 113 },
    KeyDef { name: "VolumeUp", usb_scan: 128, evdev: 115 },
    KeyDef { name: "VolumeDown", usb_scan: 129, evdev: 114 },
    KeyDef { name: "AudioNext", usb_scan: 258, evdev: 163 },
    KeyDef { name: "AudioPrev", usb_scan: 259, evdev: 165 },
    KeyDef { name: "AudioStop", usb_scan: 260, evdev: 166 },
    KeyDef { name: "AudioPlay", usb_scan: 261, evdev: 164 },
    KeyDef { name: "AudioMute", usb_scan: 262, evdev: 113 },
    KeyDef { name: "BrightnessDown", usb_scan: 275, evdev: 224 },
    KeyDef { name: "BrightnessUp", usb_scan: 276, evdev: 225 },
    KeyDef { name: "Power", usb_scan: 102, evdev: 116 },
    KeyDef { name: "Sleep", usb_scan: 282, evdev: 142 },
];

pub fn key_from_token(token: &str) -> Option<&'static KeyDef> {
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
        "pause" | "break" => "Pause",
        "-" => "Minus",
        "=" | "equal" => "Equals",
        "[" | "bracketleft" => "LeftBracket",
        "]" | "bracketright" => "RightBracket",
        "\\" => "Backslash",
        ";" => "Semicolon",
        "'" | "quoteright" => "Apostrophe",
        "`" | "quoteleft" | "dead_grave" => "Grave",
        "," => "Comma",
        "." => "Period",
        "/" => "Slash",
        "kp_enter" => "KpEnter",
        "kpadd" | "kp_add" | "kp_plus" => "KpPlus",
        "kpsubtract" | "kp_subtract" | "kp_minus" => "KpMinus",
        "kpmultiply" | "kp_multiply" => "KpMultiply",
        "kpdivide" | "kp_divide" => "KpDivide",
        "kpdecimal" | "kp_decimal" | "kp_period" | "kp_delete" | "kp_separator" => "KpPeriod",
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
        "xf86menukb" => "Menu",
        "xf86audiolowervolume" | "volumedown" => "VolumeDown",
        "xf86audioraisevolume" | "volumeup" => "VolumeUp",
        "xf86audiomute" => "Mute",
        "xf86audionext" => "AudioNext",
        "xf86audioprev" => "AudioPrev",
        "xf86audioplay" | "xf86audiopause" | "xf86audiomedia" => "AudioPlay",
        "xf86audiostop" | "xf86audiostream" => "AudioStop",
        "xf86monbrightnessup" => "BrightnessUp",
        "xf86monbrightnessdown" => "BrightnessDown",
        "xf86poweroff" => "Power",
        "xf86sleep" => "Sleep",
        _ => token.trim(),
    };
    KEY_TABLE.iter().find(|k| k.name.eq_ignore_ascii_case(alias))
}

pub fn key_from_evdev(evdev: u16) -> Option<&'static KeyDef> {
    if matches!(evdev, 29 | 42 | 56 | 125 | 97 | 54 | 100 | 126) {
        return None;
    }
    KEY_TABLE.iter().find(|k| k.evdev == evdev)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ChordSpec {
    pub mods: u8,
    pub key: &'static KeyDef,
}

impl ChordSpec {
    pub fn parse(text: &str) -> Option<Self> {
        let parts: Vec<&str> = text.split('+').map(str::trim).collect();
        if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
            return None;
        }
        let mut mods = 0u8;
        let mut key = None;
        for part in parts {
            let bit = match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "ctl" => Some(MOD_CTRL),
                "alt" | "option" | "opt" | "mod1" => Some(MOD_ALT),
                "shift" => Some(MOD_SHIFT),
                "super" | "meta" | "win" | "cmd" | "command" | "gui" | "mod4" => Some(MOD_SUPER),
                _ => None,
            };
            if let Some(bit) = bit {
                if mods & bit != 0 {
                    return None;
                }
                mods |= bit;
            } else if key.is_some() {
                return None;
            } else {
                key = Some(key_from_token(part)?);
            }
        }
        Some(Self { mods: mods & 0x0f, key: key? })
    }

    /// Translate a GTK key-press event (`hardware_keycode` = evdev + 8 on Linux X11/Wayland,
    /// falling back to `keyval_name` when hardware keycodes are non-evdev).
    pub fn from_gdk(hardware_keycode: u16, mods: u8, keyval_name: &str) -> Option<Self> {
        let key = hardware_keycode
            .checked_sub(8)
            .and_then(key_from_evdev)
            .or_else(|| {
                let trimmed = keyval_name.trim();
                // XKB names the Compose/Application key "Menu" and XF86MenuKB "XF86MenuKB".
                if trimmed.eq_ignore_ascii_case("menu") {
                    KEY_TABLE.iter().find(|k| k.name == "Application")
                } else if !trimmed.is_empty() {
                    key_from_token(trimmed)
                } else {
                    None
                }
            })?;
        Some(Self { mods: mods & 0x0f, key })
    }

    pub fn can_encode_remote(self) -> bool {
        super::input::windows_vk(self.key.usb_scan).is_some()
            || super::input::mac_keycode(self.key.usb_scan).is_some()
    }

    /// Chords consumed by the SDL viewer chrome before reaching the shortcut router.
    pub fn is_viewer_reserved(self) -> bool {
        (self.mods & (MOD_CTRL | MOD_ALT)) == (MOD_CTRL | MOD_ALT)
            && matches!(self.key.name, "M" | "F" | "G" | "K" | "Return")
    }
}

impl fmt::Display for ChordSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.mods & MOD_CTRL != 0 { f.write_str("Ctrl+")?; }
        if self.mods & MOD_ALT != 0 { f.write_str("Alt+")?; }
        if self.mods & MOD_SHIFT != 0 { f.write_str("Shift+")?; }
        if self.mods & MOD_SUPER != 0 { f.write_str("Super+")?; }
        f.write_str(self.key.name)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ListKind {
    /// Remote-first blacklist (`local_shortcuts` in `viewer.json`): kept on local desktop.
    LocalBlacklist,
    /// Local-first whitelist (`remote_shortcuts` in `viewer.json`): sent to remote host.
    RemoteWhitelist,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AddError {
    InvalidSyntax,
    ViewerReserved,
    RemoteUnsupported,
    Duplicate,
}

impl AddError {
    pub fn message(self) -> &'static str {
        use crate::i18n::s;
        match self {
            Self::InvalidSyntax => s(
                "快捷键格式无效（示例：Super+1、Alt+Super+Space、VolumeUp）",
                "Invalid shortcut (e.g. Super+1, Alt+Super+Space, VolumeUp)",
            ),
            Self::ViewerReserved => s(
                "Ctrl+Alt+M/F/G/K/Enter 已用于远控窗口自身控制，不能加入例外列表",
                "Ctrl+Alt+M/F/G/K/Enter are reserved for viewer window controls",
            ),
            Self::RemoteUnsupported => s(
                "该按键不支持编码发送到远端被控端，仅可用于本机保留黑名单",
                "This key cannot be encoded for remote hosts (only valid in the local blacklist)",
            ),
            Self::Duplicate => s("该快捷键已在列表中", "Shortcut is already in the list"),
        }
    }
}

pub fn validate_for_list(chord: ChordSpec, kind: ListKind) -> Result<String, AddError> {
    if chord.is_viewer_reserved() {
        return Err(AddError::ViewerReserved);
    }
    if kind == ListKind::RemoteWhitelist && !chord.can_encode_remote() {
        return Err(AddError::RemoteUnsupported);
    }
    Ok(chord.to_string())
}

/// Omarchy local desktop shortcuts to keep local when remote-controlling a Mac in Remote-first
/// mode: workspace & tile focus switching, Omarchy control/system menus, lock screen, Omasnap
/// capture/OCR, system panels, and volume/media/brightness, while leaving everyday Mac `Cmd`
/// chords (`Cmd+C/V/X/A/Z/S/F/W/Q/T/Space/Tab/Comma/Shift+3..5`) for the remote Mac.
pub const PRESET_OMARCHY_MAC: &[&str] = &[
    // Omarchy menus, lock screen, clipboard history & system panels (no Mac Cmd+Space/C/V/W/T clash)
    "Alt+Super+Space",
    "Super+Escape",
    "Ctrl+Super+L",
    "Ctrl+Super+V",
    "Ctrl+Super+T",
    "Ctrl+Super+W",
    "Ctrl+Super+A",
    "Ctrl+Super+N",
    "Ctrl+Super+B",
    // Workspace & tile focus navigation
    "Super+1",
    "Super+2",
    "Super+3",
    "Super+4",
    "Super+5",
    "Super+6",
    "Super+7",
    "Super+8",
    "Super+9",
    "Super+0",
    "Super+Left",
    "Super+Right",
    "Super+Up",
    "Super+Down",
    // Local screenshots, screen recording, color picker & OCR
    "PrintScreen",
    "Alt+PrintScreen",
    "Super+PrintScreen",
    "Ctrl+Super+PrintScreen",
    "Ctrl+Super+C",
    "Ctrl+Alt+Super+C",
    "Ctrl+Alt+Super+PrintScreen",
    // Local audio, media & display brightness
    "VolumeUp",
    "VolumeDown",
    "Mute",
    "AudioPlay",
    "AudioNext",
    "AudioPrev",
    "AudioStop",
    "BrightnessUp",
    "BrightnessDown",
];

/// Local-first whitelist preset: forward common remote app/window switchers & Spotlight.
pub const PRESET_REMOTE_SWITCH: &[&str] = &[
    "Super+Tab",
    "Shift+Super+Tab",
    "Super+Grave",
    "Super+Space",
    "Alt+Tab",
    "Alt+Shift+Tab",
];

/// Local-first whitelist preset for remote Mac: forward everyday `Cmd` app shortcuts while keeping
/// other local Linux desktop shortcuts on the local compositor.
pub const PRESET_REMOTE_MAC_CMD: &[&str] = &[
    "Super+Tab",
    "Shift+Super+Tab",
    "Super+Grave",
    "Super+Space",
    "Super+C",
    "Super+V",
    "Super+X",
    "Super+A",
    "Super+Z",
    "Shift+Super+Z",
    "Super+S",
    "Super+F",
    "Super+W",
    "Super+T",
    "Super+R",
    "Super+L",
    "Super+N",
    "Super+P",
    "Super+Comma",
    "Super+Slash",
];

pub fn preset_entries(preset_id: &str) -> Option<(ListKind, &'static [&'static str])> {
    match preset_id {
        "omarchy-mac" => Some((ListKind::LocalBlacklist, PRESET_OMARCHY_MAC)),
        "remote-switch" => Some((ListKind::RemoteWhitelist, PRESET_REMOTE_SWITCH)),
        "remote-mac-cmd" => Some((ListKind::RemoteWhitelist, PRESET_REMOTE_MAC_CMD)),
        _ => None,
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ShortcutPrefs {
    pub grab_keys: bool,
    pub local_shortcuts: Vec<String>,
    pub remote_shortcuts: Vec<String>,
}

impl ShortcutPrefs {
    pub fn from_json(v: &Value) -> Self {
        let grab_keys = v["grab_keys"].as_bool().unwrap_or(false);
        let local_shortcuts = parse_list_canonical(&v["local_shortcuts"], ListKind::LocalBlacklist);
        let remote_shortcuts = parse_list_canonical(&v["remote_shortcuts"], ListKind::RemoteWhitelist);
        Self { grab_keys, local_shortcuts, remote_shortcuts }
    }

    pub fn list_mut(&mut self, kind: ListKind) -> &mut Vec<String> {
        match kind {
            ListKind::LocalBlacklist => &mut self.local_shortcuts,
            ListKind::RemoteWhitelist => &mut self.remote_shortcuts,
        }
    }

    pub fn add_chord(&mut self, kind: ListKind, chord: ChordSpec) -> Result<String, AddError> {
        let canonical = validate_for_list(chord, kind)?;
        let list = self.list_mut(kind);
        if list.iter().any(|existing| existing == &canonical) {
            return Err(AddError::Duplicate);
        }
        list.push(canonical.clone());
        Ok(canonical)
    }

    pub fn add_text(&mut self, kind: ListKind, text: &str) -> Result<String, AddError> {
        let chord = ChordSpec::parse(text).ok_or(AddError::InvalidSyntax)?;
        self.add_chord(kind, chord)
    }

    pub fn remove(&mut self, kind: ListKind, text: &str) -> bool {
        let target = ChordSpec::parse(text).map_or_else(|| text.trim().to_owned(), |c| c.to_string());
        let list = self.list_mut(kind);
        let before = list.len();
        list.retain(|item| item != &target);
        list.len() != before
    }

    pub fn clear(&mut self, kind: ListKind) -> usize {
        let list = self.list_mut(kind);
        let count = list.len();
        list.clear();
        count
    }

    pub fn apply_preset(&mut self, preset_id: &str) -> Option<(ListKind, usize)> {
        let (kind, items) = preset_entries(preset_id)?;
        let mut added = 0;
        for raw in items {
            if let Some(chord) = ChordSpec::parse(raw) {
                if self.add_chord(kind, chord).is_ok() {
                    added += 1;
                }
            }
        }
        Some((kind, added))
    }

    pub fn write_into_object(&self, obj: &mut Map<String, Value>) {
        obj.insert("grab_keys".into(), json!(self.grab_keys));
        obj.insert("local_shortcuts".into(), json!(self.local_shortcuts));
        obj.insert("remote_shortcuts".into(), json!(self.remote_shortcuts));
    }
}

fn parse_list_canonical(value: &Value, kind: ListKind) -> Vec<String> {
    let Some(items) = value.as_array() else { return Vec::new() };
    let mut out = Vec::new();
    for item in items {
        let Some(chord) = item.as_str().and_then(ChordSpec::parse) else { continue };
        if kind == ListKind::RemoteWhitelist && !chord.can_encode_remote() {
            continue;
        }
        let canonical = chord.to_string();
        if !out.contains(&canonical) {
            out.push(canonical);
        }
    }
    out
}

pub fn prefs_path() -> PathBuf {
    crate::config::path()
        .parent()
        .map_or_else(|| "viewer.json".into(), |d| d.join("viewer.json"))
}

pub fn load_from_path(path: &Path) -> ShortcutPrefs {
    let Ok(text) = fs::read_to_string(path) else { return ShortcutPrefs::default() };
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return ShortcutPrefs::default() };
    ShortcutPrefs::from_json(&v)
}

pub fn load() -> ShortcutPrefs {
    load_from_path(&prefs_path())
}

/// Atomically writes a JSON preference file with 0600 permissions so live SDL sessions never
/// observe a truncated file.
pub fn write_json_atomic(path: &Path, value: &Value) -> io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_file_name(format!(".viewer.json-{:016x}", rand::random::<u64>()));
    let payload = value.to_string();
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    let result = file.write_all(payload.as_bytes()).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// Reads `path` (preserving all unrelated viewer settings such as quality, fps, volume, and
/// natural scroll), updates only the shortcut fields, and writes atomically.
pub fn save_to_path(path: &Path, prefs: &ShortcutPrefs) -> io::Result<()> {
    let mut obj = fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default();
    prefs.write_into_object(&mut obj);
    write_json_atomic(path, &Value::Object(obj))
}

pub fn save(prefs: &ShortcutPrefs) -> io::Result<()> {
    save_to_path(&prefs_path(), prefs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn parses_aliases_gdk_keys_and_rejects_reserved_or_unencodable_entries() {
        let chord = ChordSpec::parse("cmd + opt + spacebar").unwrap();
        assert_eq!(chord.to_string(), "Alt+Super+Space");

        // Linux evdev: KEY_SPACE = 57 -> hardware_keycode = 65; KEY_ESC = 1 -> hardware_keycode = 9.
        assert_eq!(
            ChordSpec::from_gdk(65, MOD_SUPER | MOD_ALT, "space").unwrap().to_string(),
            "Alt+Super+Space"
        );
        assert_eq!(
            ChordSpec::from_gdk(9, MOD_SUPER, "Escape").unwrap().to_string(),
            "Super+Escape"
        );
        // Modifier hardware keycodes (e.g. KEY_LEFTMETA = 125 -> 133) never produce a chord alone,
        // and fallback to GDK keyval name works when hardware_keycode is 0.
        assert!(ChordSpec::from_gdk(133, MOD_SUPER, "").is_none());
        assert_eq!(
            ChordSpec::from_gdk(0, 0, "XF86AudioRaiseVolume").unwrap().to_string(),
            "VolumeUp"
        );
        assert_eq!(
            ChordSpec::from_gdk(0, MOD_SHIFT, "Menu").unwrap().to_string(),
            "Shift+Application"
        );

        let mut prefs = ShortcutPrefs::default();
        assert_eq!(
            prefs.add_text(ListKind::LocalBlacklist, "Ctrl+Alt+K"),
            Err(AddError::ViewerReserved)
        );
        assert_eq!(
            prefs.add_text(ListKind::LocalBlacklist, "Ctrl+Alt+Enter"),
            Err(AddError::ViewerReserved)
        );
        assert_eq!(
            prefs.add_text(ListKind::RemoteWhitelist, "VolumeUp"),
            Err(AddError::RemoteUnsupported)
        );
        assert_eq!(
            prefs.add_text(ListKind::LocalBlacklist, "VolumeUp").unwrap(),
            "VolumeUp"
        );
        assert_eq!(
            prefs.add_text(ListKind::LocalBlacklist, "XF86AudioRaiseVolume"),
            Err(AddError::Duplicate)
        );
    }

    #[test]
    fn omarchy_and_whitelist_presets_are_valid_and_avoid_mac_cmd_conflicts() {
        let mut prefs = ShortcutPrefs::default();
        let (kind, added) = prefs.apply_preset("omarchy-mac").unwrap();
        assert_eq!(kind, ListKind::LocalBlacklist);
        assert_eq!(added, PRESET_OMARCHY_MAC.len());
        // Applying again is idempotent.
        assert_eq!(prefs.apply_preset("omarchy-mac"), Some((ListKind::LocalBlacklist, 0)));

        // Everyday Mac Cmd shortcuts must NOT be intercepted by the Omarchy-for-Mac blacklist.
        for mac_cmd in [
            "Super+C", "Super+V", "Super+X", "Super+A", "Super+Z", "Shift+Super+Z",
            "Super+S", "Super+F", "Super+W", "Super+Q", "Super+T", "Super+Space",
            "Super+Tab", "Super+Comma", "Shift+Super+3", "Shift+Super+4", "Shift+Super+5",
        ] {
            let canonical = ChordSpec::parse(mac_cmd).unwrap().to_string();
            assert!(
                !prefs.local_shortcuts.contains(&canonical),
                "Omarchy Mac blacklist should leave {canonical} for remote Mac"
            );
        }
        // Essential Omarchy navigation/system/media keys must be present.
        for local_keep in [
            "Alt+Super+Space", "Super+Escape", "Ctrl+Super+L", "Super+1", "Super+0",
            "Super+Left", "PrintScreen", "VolumeUp", "BrightnessUp",
        ] {
            assert!(prefs.local_shortcuts.contains(&local_keep.to_owned()));
        }

        let (w_kind, w_added) = prefs.apply_preset("remote-switch").unwrap();
        assert_eq!(w_kind, ListKind::RemoteWhitelist);
        assert_eq!(w_added, PRESET_REMOTE_SWITCH.len());
        let (_, m_added) = prefs.apply_preset("remote-mac-cmd").unwrap();
        assert!(m_added > 0);
        for item in &prefs.remote_shortcuts {
            let chord = ChordSpec::parse(item).unwrap();
            assert!(chord.can_encode_remote());
            assert!(!chord.is_viewer_reserved());
        }
    }

    #[test]
    fn atomic_save_preserves_other_viewer_preferences_and_0600_mode() {
        let dir = std::env::temp_dir().join(format!("uu-shortcut-prefs-{:016x}", rand::random::<u64>()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("viewer.json");
        fs::write(&path, r#"{"quality":4,"fps":90,"volume":55,"follow_natural_scroll":true,"custom_extra":"kept"}"#).unwrap();

        let mut prefs = load_from_path(&path);
        assert!(!prefs.grab_keys);
        prefs.grab_keys = true;
        prefs.add_text(ListKind::LocalBlacklist, "Super+1").unwrap();
        prefs.add_text(ListKind::RemoteWhitelist, "Super+Tab").unwrap();
        save_to_path(&path, &prefs).unwrap();

        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let raw: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["quality"], 4);
        assert_eq!(raw["fps"], 90);
        assert_eq!(raw["volume"], 55);
        assert_eq!(raw["follow_natural_scroll"], true);
        assert_eq!(raw["custom_extra"], "kept");
        assert_eq!(raw["grab_keys"], true);
        assert_eq!(raw["local_shortcuts"], json!(["Super+1"]));
        assert_eq!(raw["remote_shortcuts"], json!(["Super+Tab"]));

        let reloaded = load_from_path(&path);
        assert_eq!(reloaded, prefs);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(feature = "viewer-sdl")]
    #[test]
    fn key_table_matches_sdl_shortcut_router_definitions() {
        use crate::viewer::shortcuts::{scancode_to_evdev, Shortcut};
        for def in KEY_TABLE {
            let text = format!("Ctrl+{}", def.name);
            let spec = ChordSpec::parse(&text).unwrap();
            let sdl_chord = Shortcut::parse(&text).expect(def.name);
            assert_eq!(spec.to_string(), sdl_chord.to_string());
            assert_eq!(def.usb_scan, sdl_chord.key as i32, "USB HID mismatch for {}", def.name);
            assert_eq!(Some(def.evdev), scancode_to_evdev(sdl_chord.key), "evdev mismatch for {}", def.name);
            assert_eq!(spec.can_encode_remote(), sdl_chord.can_encode_remote(), "remote encode mismatch for {}", def.name);
        }
    }
}

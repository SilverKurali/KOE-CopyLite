pub const STANDALONE_BUS_NAME: &str = "org.silverkurali.KoeCopyLite";
pub const STANDALONE_OBJECT_PATH: &str = "/org/silverkurali/KoeCopyLite";

pub const BRIDGE_BUS_NAME: &str = "org.silverkurali.Koe.ClipboardBridge";
pub const BRIDGE_OBJECT_PATH: &str = "/org/silverkurali/Koe/ClipboardBridge";
pub const BRIDGE_INTERFACE: &str = "org.silverkurali.Koe.ClipboardBridge";

pub const SENSITIVE_MIME_HINT: &str = "x-kde-passwordManagerHint";

const SUPER_V_BINDING: &str = "<Super>v";

const TERMINAL_WM_CLASSES: &[&str] = &[
    "org.gnome.ptyxis",
    "ptyxis",
    "org.gnome.terminal",
    "gnome-terminal",
    "gnome-terminal-server",
    "alacritty",
    "kitty",
    "foot",
    "footclient",
    "wezterm",
    "org.wezfurlong.wezterm",
    "ghostty",
    "com.mitchellh.ghostty",
    "konsole",
    "org.kde.konsole",
    "tilix",
    "com.gexperts.tilix",
];

pub fn is_terminal_wm_class(wm_class: &str) -> bool {
    let normalized = wm_class.trim().to_ascii_lowercase();
    TERMINAL_WM_CLASSES.contains(&normalized.as_str())
}

pub fn toggle_message_tray_without_super_v(bindings: &[String]) -> Vec<String> {
    bindings
        .iter()
        .filter(|b| !b.eq_ignore_ascii_case(SUPER_V_BINDING))
        .cloned()
        .collect()
}

pub fn toggle_message_tray_with_super_v(bindings: &[String]) -> Vec<String> {
    if bindings.iter().any(|b| b.eq_ignore_ascii_case(SUPER_V_BINDING)) {
        return bindings.to_vec();
    }
    let mut restored = Vec::with_capacity(bindings.len() + 1);
    restored.push(SUPER_V_BINDING.to_string());
    restored.extend(bindings.iter().cloned());
    restored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dbus_constants_and_sensitive_hint_are_valid() {
        assert_eq!(STANDALONE_BUS_NAME, "org.silverkurali.KoeCopyLite");
        assert_eq!(STANDALONE_OBJECT_PATH, "/org/silverkurali/KoeCopyLite");
        assert_eq!(BRIDGE_BUS_NAME, "org.silverkurali.Koe.ClipboardBridge");
        assert_eq!(BRIDGE_OBJECT_PATH, "/org/silverkurali/Koe/ClipboardBridge");
        assert_eq!(BRIDGE_INTERFACE, "org.silverkurali.Koe.ClipboardBridge");
        assert_eq!(SENSITIVE_MIME_HINT, "x-kde-passwordManagerHint");
    }

    #[test]
    fn terminal_wm_class_matches_known_terminals() {
        for wm_class in [
            "org.gnome.Ptyxis",
            "org.gnome.Terminal",
            "Alacritty",
            "alacritty",
            "kitty",
            "foot",
            "wezterm",
            "org.wezfurlong.wezterm",
            "ghostty",
            "com.mitchellh.ghostty",
            "konsole",
            "org.kde.konsole",
            "tilix",
            "com.gexperts.tilix",
        ] {
            assert!(
                is_terminal_wm_class(wm_class),
                "expected terminal match for {wm_class}"
            );
        }
    }

    #[test]
    fn terminal_wm_class_rejects_non_terminals() {
        for wm_class in ["firefox", "code", "org.gnome.Nautilus", "", "football"] {
            assert!(
                !is_terminal_wm_class(wm_class),
                "expected non-terminal for {wm_class}"
            );
        }
    }

    #[test]
    fn toggle_message_tray_without_super_v_removes_and_preserves_order() {
        let initial = vec![
            "<Super>v".to_string(),
            "<Super>m".to_string(),
            "<Primary><Alt>v".to_string(),
        ];
        let once = toggle_message_tray_without_super_v(&initial);
        assert_eq!(once, vec!["<Super>m", "<Primary><Alt>v"]);

        let twice = toggle_message_tray_without_super_v(&once);
        assert_eq!(twice, once);

        let lower = vec!["<super>v".to_string(), "<Super>m".to_string()];
        assert_eq!(toggle_message_tray_without_super_v(&lower), vec!["<Super>m"]);
    }

    #[test]
    fn toggle_message_tray_with_super_v_prepends_and_is_idempotent() {
        let without = vec!["<Super>m".to_string()];
        let restored = toggle_message_tray_with_super_v(&without);
        assert_eq!(restored, vec!["<Super>v", "<Super>m"]);

        let again = toggle_message_tray_with_super_v(&restored);
        assert_eq!(again, vec!["<Super>v", "<Super>m"]);

        let already_lower = vec!["<super>v".to_string(), "<Super>m".to_string()];
        assert_eq!(toggle_message_tray_with_super_v(&already_lower), already_lower);
    }
}

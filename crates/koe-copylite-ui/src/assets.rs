use gtk4::{gdk, glib, prelude::*};
use libadwaita as adw;
use tracing::warn;

/// Choice 3 dual-layer translucent stacked-card monochrome header icon.
pub const HEADER_STACK_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="64" height="64"><rect x="6" y="2.5" width="9.5" height="9.5" rx="2.6" fill="currentColor" opacity="0.28"/><rect x="2.5" y="6" width="9.5" height="9.5" rx="2.6" fill="currentColor" opacity="0.90"/></svg>"#;

/// Monochrome outline pushpin icon for unpinned items.
pub const PIN_OUTLINE_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="64" height="64" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M9.8 2.2 L13.8 6.2 L12.6 7.4 L11.4 6.6 L8.6 9.4 L9.2 11.4 L8.0 12.6 L3.4 8.0 L4.6 6.8 L6.6 7.4 L9.4 4.6 L8.6 3.4 Z"/><line x1="5.7" y1="10.3" x2="2.4" y2="13.6"/></svg>"#;

/// Monochrome filled pushpin icon for pinned items.
pub const PIN_FILLED_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" width="64" height="64"><path d="M9.8 2.2 L13.8 6.2 L12.6 7.4 L11.4 6.6 L8.6 9.4 L9.2 11.4 L8.0 12.6 L3.4 8.0 L4.6 6.8 L6.6 7.4 L9.4 4.6 L8.6 3.4 Z" fill="currentColor"/><line x1="5.7" y1="10.3" x2="2.4" y2="13.6" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/></svg>"#;

pub fn tint_svg(svg: &str, color_hex: &str) -> String {
    svg.replace("currentColor", color_hex)
}

pub fn header_icon_color(is_dark: bool) -> &'static str {
    if is_dark { "#ffffff" } else { "#1e1e1e" }
}

pub fn pin_outline_color(is_dark: bool) -> &'static str {
    if is_dark { "#d4d4da" } else { "#3e3e46" }
}

pub fn default_pin_accent_color(is_dark: bool) -> &'static str {
    if is_dark { "#78aeed" } else { "#1c71d8" }
}

/// Reads the live GNOME accent color from `AdwStyleManager` at runtime when
/// Libadwaita 1.6+ properties are available (keeping the crate feature floor at `v1_4`).
pub fn resolve_accent_hex(style_manager: &adw::StyleManager, is_dark: bool) -> String {
    if style_manager.find_property("accent-color-rgba").is_some()
        && let Ok(rgba) = style_manager
            .property_value("accent-color-rgba")
            .get::<gdk::RGBA>()
        && rgba.alpha() > 0.0
    {
        return rgba_to_hex(rgba);
    }
    default_pin_accent_color(is_dark).to_owned()
}

pub fn rgba_to_hex(rgba: gdk::RGBA) -> String {
    let r = (rgba.red().clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (rgba.green().clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (rgba.blue().clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02x}{g:02x}{b:02x}")
}

pub fn texture_from_svg(svg: &str, color_hex: &str) -> Option<gdk::Texture> {
    let tinted = tint_svg(svg, color_hex);
    let bytes = glib::Bytes::from_owned(tinted.into_bytes());
    match gdk::Texture::from_bytes(&bytes) {
        Ok(texture) => Some(texture),
        Err(err) => {
            warn!(?err, "failed to decode embedded SVG texture");
            None
        }
    }
}

pub fn image_from_svg(svg: &str, color_hex: &str, pixel_size: i32) -> gtk4::Image {
    let image = gtk4::Image::new();
    image.set_pixel_size(pixel_size);
    if let Some(texture) = texture_from_svg(svg, color_hex) {
        image.set_paintable(Some(&texture));
    }
    image
}

pub fn update_image_svg(image: &gtk4::Image, svg: &str, color_hex: &str) {
    if let Some(texture) = texture_from_svg(svg, color_hex) {
        image.set_paintable(Some(&texture));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_emoji_codepoint(c: char) -> bool {
        let u = c as u32;
        matches!(
            u,
            0x1F000..=0x1FAFF
                | 0x2600..=0x26FF
                | 0x2700..=0x27BF
                | 0xFE00..=0xFE0F
                | 0x200D
                | 0x2300..=0x23FF
        )
    }

    fn assert_valid_svg_xml(svg: &str, name: &str) {
        let trimmed = svg.trim();
        assert!(
            trimmed.starts_with("<svg ") && trimmed.ends_with("</svg>"),
            "{name} must start with <svg and end with </svg>"
        );
        assert!(
            trimmed.contains("xmlns=\"http://www.w3.org/2000/svg\""),
            "{name} must declare SVG XML namespace"
        );
        assert!(trimmed.contains("viewBox="), "{name} must declare viewBox");
        assert!(
            trimmed.contains("currentColor"),
            "{name} must be monochrome using currentColor"
        );
        assert!(
            !trimmed.chars().any(is_emoji_codepoint),
            "{name} must not contain any emoji codepoints"
        );

        let mut depth: i32 = 0;
        let mut pos = 0;
        while let Some(rel_lt) = trimmed[pos..].find('<') {
            let start = pos + rel_lt;
            let rel_gt = trimmed[start..]
                .find('>')
                .unwrap_or_else(|| panic!("{name} has unclosed '<'"));
            let tag = &trimmed[start + 1..start + rel_gt];
            assert!(!tag.is_empty(), "{name} has empty tag");
            if tag.starts_with('/') {
                depth -= 1;
                assert!(depth >= 0, "{name} has unexpected closing tag </{tag}>");
            } else if tag.ends_with('/') {
                // self-closing element
            } else {
                depth += 1;
            }
            pos = start + rel_gt + 1;
        }
        assert_eq!(depth, 0, "{name} has unbalanced XML tags");
    }

    #[test]
    fn header_stack_svg_matches_choice_3_spec() {
        assert_valid_svg_xml(HEADER_STACK_SVG, "HEADER_STACK_SVG");
        assert!(HEADER_STACK_SVG.contains("x=\"6\" y=\"2.5\" width=\"9.5\" height=\"9.5\" rx=\"2.6\""));
        assert!(HEADER_STACK_SVG.contains("x=\"2.5\" y=\"6\" width=\"9.5\" height=\"9.5\" rx=\"2.6\""));
        assert!(HEADER_STACK_SVG.contains("0.28"));
        assert!(HEADER_STACK_SVG.contains("0.90"));
    }

    #[test]
    fn pin_svgs_are_valid_monochrome_without_emoji() {
        assert_valid_svg_xml(PIN_OUTLINE_SVG, "PIN_OUTLINE_SVG");
        assert_valid_svg_xml(PIN_FILLED_SVG, "PIN_FILLED_SVG");
        assert_ne!(PIN_OUTLINE_SVG, PIN_FILLED_SVG);
    }

    #[test]
    fn tint_svg_replaces_current_color() {
        let tinted_dark = tint_svg(HEADER_STACK_SVG, "#ffffff");
        assert!(!tinted_dark.contains("currentColor"));
        assert!(tinted_dark.contains("#ffffff"));

        let tinted_light = tint_svg(HEADER_STACK_SVG, "#1e1e1e");
        assert!(!tinted_light.contains("currentColor"));
        assert!(tinted_light.contains("#1e1e1e"));
    }

    #[test]
    fn rgba_to_hex_formats_clamped_lowercase_hex() {
        assert_eq!(rgba_to_hex(gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)), "#ffffff");
        assert_eq!(rgba_to_hex(gdk::RGBA::new(0.0, 0.0, 0.0, 1.0)), "#000000");
        assert_eq!(
            rgba_to_hex(gdk::RGBA::new(0.11, 0.44, 0.85, 1.0)),
            "#1c70d9"
        );
    }
}

pub mod assets;
mod card;
pub mod history_view;
pub mod lifecycle;
pub mod popup;

use std::sync::Once;

use gtk4::{gdk, glib, prelude::*};
use libadwaita as adw;

pub use assets::{
    HEADER_STACK_SVG, PIN_FILLED_SVG, PIN_OUTLINE_SVG, default_pin_accent_color,
    header_icon_color, image_from_svg, pin_outline_color, rgba_to_hex, texture_from_svg,
    tint_svg, update_image_svg,
};
pub use history_view::{ClipboardHistoryView, HistoryViewCallbacks};
pub use lifecycle::{
    BLUR_HIDE_GRACE, NavigationState, PopupLifecycleGuard, flattened_item_ids, item_id_at,
};
pub use popup::{ClipboardPopupWindow, PopupCallbacks};

const STYLE_CSS: &str = include_str!("style.css");

static CSS_INIT: Once = Once::new();

/// Registers the Style B stylesheet once on the default GDK display.
///
/// Calling this before a display exists is a harmless no-op so it may be
/// invoked safely from both standalone popup and embedded Koe views.
pub fn ensure_css_loaded() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    CSS_INIT.call_once(|| {
        let provider = gtk4::CssProvider::new();
        provider.load_from_string(STYLE_CSS);
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    });
}

pub(crate) fn apply_theme_class(widget: &impl IsA<gtk4::Widget>, is_dark: bool) {
    if is_dark {
        widget.add_css_class("dark");
        widget.remove_css_class("light");
    } else {
        widget.add_css_class("light");
        widget.remove_css_class("dark");
    }
}

pub(crate) struct ThemeSyncHandle {
    style_manager: adw::StyleManager,
    handler_id: Option<glib::SignalHandlerId>,
}

impl ThemeSyncHandle {
    pub(crate) fn new(style_manager: adw::StyleManager, handler_id: glib::SignalHandlerId) -> Self {
        Self {
            style_manager,
            handler_id: Some(handler_id),
        }
    }
}

impl Drop for ThemeSyncHandle {
    fn drop(&mut self) {
        if let Some(id) = self.handler_id.take() {
            self.style_manager.disconnect(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn style_css_parses_without_errors() {
        if gtk4::init().is_err() {
            return;
        }
        let provider = gtk4::CssProvider::new();
        let errors: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let errors_cb = errors.clone();
        provider.connect_parsing_error(move |_, section, error| {
            let start = section.start_location();
            errors_cb.borrow_mut().push(format!(
                "line {}:{}: {}",
                start.lines() + 1,
                start.line_chars() + 1,
                error.message()
            ));
        });
        provider.load_from_string(STYLE_CSS);
        assert!(
            errors.borrow().is_empty(),
            "style.css parse errors: {:?}",
            errors.borrow()
        );
    }

    #[test]
    fn embedded_svgs_decode_into_gdk_textures() {
        for (name, svg, color) in [
            ("HEADER_STACK_SVG_DARK", HEADER_STACK_SVG, "#ffffff"),
            ("HEADER_STACK_SVG_LIGHT", HEADER_STACK_SVG, "#1e1e1e"),
            ("PIN_OUTLINE_SVG", PIN_OUTLINE_SVG, "#d4d4da"),
            ("PIN_FILLED_SVG", PIN_FILLED_SVG, "#78aeed"),
        ] {
            let tex = texture_from_svg(svg, color)
                .unwrap_or_else(|| panic!("{name} failed to decode via gdk::Texture::from_bytes"));
            assert_eq!((tex.width(), tex.height()), (64, 64), "{name} dimensions");
        }
    }
}

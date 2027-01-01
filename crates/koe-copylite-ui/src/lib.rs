pub mod assets;
mod card;
pub mod history_view;
pub mod lifecycle;
pub mod popup;
pub mod thumbnail;

use std::sync::Once;

use gtk4::{gdk, glib, prelude::*};
use libadwaita as adw;

pub use assets::{
    HEADER_STACK_SVG, PIN_FILLED_SVG, PIN_OUTLINE_SVG, default_pin_accent_color,
    header_icon_color, image_from_svg, pin_outline_color, resolve_accent_hex, rgba_to_hex,
    texture_from_svg, tint_svg, update_image_svg,
};
pub use history_view::{ClipboardHistoryView, HistoryViewCallbacks};
pub use lifecycle::{
    BLUR_HIDE_GRACE, NavigationState, PopupLifecycleGuard, flattened_item_ids, item_id_at,
};
pub use popup::{ClipboardPopupWindow, PopupCallbacks};
pub use thumbnail::{
    BoundedCache, HISTORY_THUMB_BOX_HEIGHT, HISTORY_THUMB_BOX_WIDTH, HISTORY_THUMB_MAX_DIM,
    THUMB_BOX_HEIGHT, THUMB_BOX_WIDTH, THUMB_MAX_DIM, THUMBNAIL_CACHE_CAPACITY,
    history_thumbnail_decode_size, thumbnail_decode_size,
};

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
    handler_ids: Vec<glib::SignalHandlerId>,
}

impl ThemeSyncHandle {
    pub(crate) fn connect(
        style_manager: &adw::StyleManager,
        on_change: impl Fn(&adw::StyleManager) + 'static,
    ) -> Self {
        let cb = std::rc::Rc::new(on_change);
        let mut handler_ids = Vec::with_capacity(2);

        {
            let cb = cb.clone();
            handler_ids.push(style_manager.connect_dark_notify(move |mgr| cb(mgr)));
        }

        // Subscribe to Libadwaita 1.6+ accent-color notifications dynamically while
        // keeping Cargo's feature floor at `v1_4`.
        if style_manager.find_property("accent-color-rgba").is_some() {
            let cb = cb.clone();
            handler_ids.push(
                style_manager.connect_notify_local(Some("accent-color-rgba"), move |mgr, _| {
                    cb(mgr);
                }),
            );
        } else if style_manager.find_property("accent-color").is_some() {
            let cb = cb.clone();
            handler_ids.push(
                style_manager.connect_notify_local(Some("accent-color"), move |mgr, _| {
                    cb(mgr);
                }),
            );
        }

        Self {
            style_manager: style_manager.clone(),
            handler_ids,
        }
    }
}

impl Drop for ThemeSyncHandle {
    fn drop(&mut self) {
        for id in self.handler_ids.drain(..) {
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
        assert!(
            STYLE_CSS.contains(".koe-clip-history-view.dark .koe-clip-card:focus-within"),
            "missing dark :focus-within rule for ClipboardHistoryView"
        );
        assert!(
            STYLE_CSS.contains(".koe-clip-history-view.light .koe-clip-card:focus-within"),
            "missing light :focus-within rule for ClipboardHistoryView"
        );
        assert!(
            STYLE_CSS.contains(".koe-clip-action-btn:focus-visible"),
            "missing :focus-visible ring for action buttons in ClipboardHistoryView"
        );

        // Verify live AdwStyleManager accent lookup & ThemeSyncHandle connect/drop
        // in the same GTK-initialized test thread so parallel unit tests never race init.
        if adw::init().is_ok() {
            let mgr = adw::StyleManager::default();
            let accent = resolve_accent_hex(&mgr, mgr.is_dark());
            assert_eq!(accent.len(), 7, "accent hex should be #rrggbb: {accent}");
            assert!(accent.starts_with('#'), "accent hex should start with #");
            let sync = ThemeSyncHandle::connect(&mgr, |_| {});
            drop(sync);
        }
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

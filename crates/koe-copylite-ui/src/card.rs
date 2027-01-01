use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::{glib, pango, prelude::*};
use koe_copylite_core::{ClipboardContent, ClipboardItem, text_preview};
use libadwaita as adw;

use crate::assets::{
    PIN_FILLED_SVG, PIN_OUTLINE_SVG, image_from_svg, pin_outline_color, resolve_accent_hex,
    rgba_to_hex, update_image_svg,
};
use crate::thumbnail::ThumbnailCache;

const COMPACT_IMAGE_HEIGHT: i32 = 60;
const EXPANDED_IMAGE_MIN_HEIGHT: i32 = 110;
const EXPANDED_IMAGE_MAX_HEIGHT: i32 = 260;
const EXPANDED_IMAGE_DEFAULT_HEIGHT: i32 = 180;
const EXPANDED_IMAGE_TARGET_WIDTH: f64 = 620.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardPresentation {
    CompactPopup,
    ExpandedHistory,
}

pub(crate) fn expanded_image_preview_height(width: u32, height: u32) -> i32 {
    if width == 0 || height == 0 {
        return EXPANDED_IMAGE_DEFAULT_HEIGHT;
    }
    let natural = (EXPANDED_IMAGE_TARGET_WIDTH * f64::from(height) / f64::from(width)).round() as i32;
    natural.clamp(EXPANDED_IMAGE_MIN_HEIGHT, EXPANDED_IMAGE_MAX_HEIGHT)
}

#[derive(Clone)]
pub(crate) struct CardCallbacks {
    pub on_activate: Rc<dyn Fn(i64)>,
    pub on_toggle_pin: Rc<dyn Fn(i64)>,
    pub on_delete: Rc<dyn Fn(i64)>,
}

pub(crate) struct CardHandles {
    pub root: gtk4::Box,
    pub item_id: i64,
    pinned: bool,
    pin_btn: gtk4::Button,
    pin_icon: gtk4::Image,
    last_pin_hex: Rc<RefCell<String>>,
}

impl CardHandles {
    pub fn set_focused(&self, focused: bool) {
        if focused {
            self.root.add_css_class("focused");
        } else {
            self.root.remove_css_class("focused");
        }
    }

    pub fn update_theme(&self, style_manager: &adw::StyleManager) {
        let is_dark = style_manager.is_dark();
        if self.pinned {
            // Apply live StyleManager accent color (never hardcoded blue on Adwaita 1.6+),
            // then reconcile against the post-restyle widget CSS `@accent_color`.
            let target = resolve_accent_hex(style_manager, is_dark);
            apply_pin_svg_if_changed(&self.pin_icon, PIN_FILLED_SVG, &self.last_pin_hex, &target);
            schedule_css_accent_sync(&self.pin_btn, &self.pin_icon, &self.last_pin_hex);
        } else {
            apply_pin_svg_if_changed(
                &self.pin_icon,
                PIN_OUTLINE_SVG,
                &self.last_pin_hex,
                pin_outline_color(is_dark),
            );
        }
    }
}

fn apply_pin_svg_if_changed(
    pin_icon: &gtk4::Image,
    svg: &str,
    last_hex: &RefCell<String>,
    new_hex: &str,
) {
    if last_hex.borrow().eq_ignore_ascii_case(new_hex) {
        return;
    }
    update_image_svg(pin_icon, svg, new_hex);
    *last_hex.borrow_mut() = new_hex.to_owned();
}

fn sync_pin_from_widget_color(
    btn: &gtk4::Button,
    icon: &gtk4::Image,
    last_hex: &RefCell<String>,
) {
    if !btn.is_realized() {
        return;
    }
    let color = btn.color();
    if color.alpha() > 0.0 {
        let hex = rgba_to_hex(color);
        apply_pin_svg_if_changed(icon, PIN_FILLED_SVG, last_hex, &hex);
    }
}

fn schedule_css_accent_sync(
    pin_btn: &gtk4::Button,
    pin_icon: &gtk4::Image,
    last_hex: &Rc<RefCell<String>>,
) {
    let icon_weak = pin_icon.downgrade();
    let last_hex = last_hex.clone();
    // Wait until the frame after CSS restyle so `btn.color()` reflects the updated
    // `@accent_color` for the new dark/light or accent preference without flashing.
    let remaining_ticks = Cell::new(2u8);
    pin_btn.add_tick_callback(move |btn, _| {
        let left = remaining_ticks.get().saturating_sub(1);
        remaining_ticks.set(left);
        if left > 0 {
            return glib::ControlFlow::Continue;
        }
        if let Some(icon) = icon_weak.upgrade() {
            sync_pin_from_widget_color(btn, &icon, &last_hex);
        }
        glib::ControlFlow::Break
    });
    pin_btn.queue_draw();
}

pub(crate) fn build_card(
    item: &ClipboardItem,
    style_manager: &adw::StyleManager,
    thumbnail_cache: &mut ThumbnailCache,
    allow_body_focus: bool,
    presentation: CardPresentation,
    callbacks: &CardCallbacks,
) -> CardHandles {
    let is_dark = style_manager.is_dark();
    let item_id = item.id;
    let pinned = item.pinned;

    let root = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(10)
        .hexpand(true)
        .css_classes(["koe-clip-card"])
        .build();
    if pinned {
        root.add_css_class("pinned");
    }

    let body_content: gtk4::Widget = match &item.content {
        ClipboardContent::Text { text } => gtk4::Label::builder()
            .label(text_preview(text))
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .lines(2)
            .ellipsize(pango::EllipsizeMode::End)
            .single_line_mode(false)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .css_classes(["koe-clip-card-text"])
            .build()
            .upcast(),
        ClipboardContent::Image {
            path,
            width,
            height,
            format,
            ..
        } => {
            let (frame_height, content_fit, is_expanded) = match presentation {
                CardPresentation::CompactPopup => {
                    (COMPACT_IMAGE_HEIGHT, gtk4::ContentFit::Cover, false)
                }
                CardPresentation::ExpandedHistory => (
                    expanded_image_preview_height(*width, *height),
                    gtk4::ContentFit::Contain,
                    true,
                ),
            };

            let frame = gtk4::Overlay::builder()
                .height_request(frame_height)
                .hexpand(true)
                .overflow(gtk4::Overflow::Hidden)
                .css_classes(["koe-clip-image-frame"])
                .build();
            if is_expanded {
                frame.add_css_class("expanded");
            }

            if let Some(texture) =
                thumbnail_cache.load_or_get(&item.content_hash, path, *width, *height)
            {
                let picture = gtk4::Picture::builder()
                    .paintable(&texture)
                    .content_fit(content_fit)
                    .can_shrink(true)
                    .height_request(frame_height)
                    .hexpand(true)
                    .build();
                frame.set_child(Some(&picture));
            } else {
                let missing = gtk4::Label::builder()
                    .label("图片不可用")
                    .halign(gtk4::Align::Center)
                    .valign(gtk4::Align::Center)
                    .height_request(frame_height)
                    .css_classes(["koe-clip-image-missing"])
                    .build();
                frame.set_child(Some(&missing));
            }

            let pill = gtk4::Label::builder()
                .label(format!("{width} × {height} · {format}"))
                .halign(gtk4::Align::Start)
                .valign(gtk4::Align::End)
                .css_classes(["koe-clip-image-pill"])
                .build();
            frame.add_overlay(&pill);
            frame.upcast()
        }
    };

    let body_btn = gtk4::Button::builder()
        .child(&body_content)
        .has_frame(false)
        .hexpand(true)
        .focusable(allow_body_focus)
        .css_classes(["koe-clip-card-body"])
        .build();
    {
        let on_activate = callbacks.on_activate.clone();
        body_btn.connect_clicked(move |_| (on_activate)(item_id));
    }

    let actions = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(4)
        .valign(gtk4::Align::Center)
        .halign(gtk4::Align::End)
        .css_classes(["koe-clip-card-actions"])
        .build();

    let (pin_svg, pin_color, pin_tooltip) = if pinned {
        (
            PIN_FILLED_SVG,
            resolve_accent_hex(style_manager, is_dark),
            "取消固定",
        )
    } else {
        (
            PIN_OUTLINE_SVG,
            pin_outline_color(is_dark).to_owned(),
            "固定",
        )
    };
    let pin_icon = image_from_svg(pin_svg, &pin_color, 14);
    let last_pin_hex = Rc::new(RefCell::new(pin_color));
    let pin_btn = gtk4::Button::builder()
        .child(&pin_icon)
        .width_request(30)
        .height_request(30)
        .valign(gtk4::Align::Center)
        .halign(gtk4::Align::Center)
        .focusable(allow_body_focus)
        .tooltip_text(pin_tooltip)
        .css_classes(["flat", "circular", "koe-clip-action-btn", "koe-clip-pin-btn"])
        .build();
    if pinned {
        pin_btn.add_css_class("pinned");
        let icon_weak = pin_icon.downgrade();
        let last_hex = last_pin_hex.clone();
        pin_btn.connect_realize(move |btn| {
            if let Some(icon) = icon_weak.upgrade() {
                sync_pin_from_widget_color(btn, &icon, &last_hex);
            }
        });
    }
    {
        let on_toggle_pin = callbacks.on_toggle_pin.clone();
        pin_btn.connect_clicked(move |_| (on_toggle_pin)(item_id));
    }

    let delete_btn = gtk4::Button::from_icon_name("user-trash-symbolic");
    delete_btn.set_width_request(30);
    delete_btn.set_height_request(30);
    delete_btn.set_valign(gtk4::Align::Center);
    delete_btn.set_halign(gtk4::Align::Center);
    delete_btn.set_focusable(allow_body_focus);
    delete_btn.set_tooltip_text(Some("删除"));
    delete_btn.set_css_classes(&[
        "flat",
        "circular",
        "koe-clip-action-btn",
        "koe-clip-delete-btn",
    ]);
    {
        let on_delete = callbacks.on_delete.clone();
        delete_btn.connect_clicked(move |_| (on_delete)(item_id));
    }

    actions.append(&pin_btn);
    actions.append(&delete_btn);

    root.append(&body_btn);
    root.append(&actions);

    CardHandles {
        root,
        item_id,
        pinned,
        pin_btn,
        pin_icon,
        last_pin_hex,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expanded_image_preview_height_scales_and_clamps_cleanly() {
        assert_eq!(expanded_image_preview_height(0, 0), 180);
        assert_eq!(expanded_image_preview_height(1285, 786), 260);
        assert_eq!(expanded_image_preview_height(1920, 400), 129);
        assert_eq!(expanded_image_preview_height(2400, 100), 110);
        assert_eq!(expanded_image_preview_height(600, 1200), 260);
    }
}

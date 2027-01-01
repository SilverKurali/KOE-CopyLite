use std::rc::Rc;

use gtk4::{gdk, gio, glib, pango, prelude::*};
use koe_copylite_core::{ClipboardContent, ClipboardItem, text_preview};

use crate::assets::{
    PIN_FILLED_SVG, PIN_OUTLINE_SVG, default_pin_accent_color, image_from_svg, pin_outline_color,
    rgba_to_hex, update_image_svg,
};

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
}

impl CardHandles {
    pub fn set_focused(&self, focused: bool) {
        if focused {
            self.root.add_css_class("focused");
        } else {
            self.root.remove_css_class("focused");
        }
    }

    pub fn update_theme(&self, is_dark: bool) {
        if self.pinned {
            update_image_svg(
                &self.pin_icon,
                PIN_FILLED_SVG,
                default_pin_accent_color(is_dark),
            );
            refresh_pinned_icon_on_next_tick(&self.pin_btn, &self.pin_icon);
        } else {
            update_image_svg(&self.pin_icon, PIN_OUTLINE_SVG, pin_outline_color(is_dark));
        }
    }
}

fn refresh_pinned_icon_on_next_tick(pin_btn: &gtk4::Button, pin_icon: &gtk4::Image) {
    let btn_weak = pin_btn.downgrade();
    let icon_weak = pin_icon.downgrade();
    glib::idle_add_local_once(move || {
        let (Some(btn), Some(icon)) = (btn_weak.upgrade(), icon_weak.upgrade()) else {
            return;
        };
        if btn.is_realized() {
            let color = btn.color();
            if color.alpha() > 0.0 {
                update_image_svg(&icon, PIN_FILLED_SVG, &rgba_to_hex(color));
            }
        }
    });
}

pub(crate) fn build_card(
    item: &ClipboardItem,
    is_dark: bool,
    allow_body_focus: bool,
    callbacks: &CardCallbacks,
) -> CardHandles {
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
            let frame = gtk4::Overlay::builder()
                .height_request(60)
                .hexpand(true)
                .overflow(gtk4::Overflow::Hidden)
                .css_classes(["koe-clip-image-frame"])
                .build();

            let loaded_texture = path
                .is_file()
                .then(|| gdk::Texture::from_file(&gio::File::for_path(path)).ok())
                .flatten();

            if let Some(texture) = loaded_texture {
                let picture = gtk4::Picture::builder()
                    .paintable(&texture)
                    .content_fit(gtk4::ContentFit::Cover)
                    .can_shrink(true)
                    .height_request(60)
                    .hexpand(true)
                    .build();
                frame.set_child(Some(&picture));
            } else {
                let missing = gtk4::Label::builder()
                    .label("图片不可用")
                    .halign(gtk4::Align::Center)
                    .valign(gtk4::Align::Center)
                    .height_request(60)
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
            default_pin_accent_color(is_dark),
            "取消固定",
        )
    } else {
        (PIN_OUTLINE_SVG, pin_outline_color(is_dark), "固定")
    };
    let pin_icon = image_from_svg(pin_svg, pin_color, 14);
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
        pin_btn.connect_realize(move |btn| {
            let color = btn.color();
            if color.alpha() > 0.0
                && let Some(icon) = icon_weak.upgrade()
            {
                update_image_svg(&icon, PIN_FILLED_SVG, &rgba_to_hex(color));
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
    }
}

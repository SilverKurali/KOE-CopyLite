use std::cell::RefCell;
use std::rc::Rc;

use gtk4::prelude::*;
use koe_copylite_core::GroupedItems;
use libadwaita as adw;

use crate::assets::{HEADER_STACK_SVG, header_icon_color, image_from_svg, update_image_svg};
use crate::card::{CardCallbacks, CardHandles, CardPresentation, build_card};
use crate::popup::clear_box_children;
use crate::thumbnail::ThumbnailCache;
use crate::{ThemeSyncHandle, apply_theme_class, ensure_css_loaded};

#[derive(Clone)]
pub struct HistoryViewCallbacks {
    pub on_activate: Rc<dyn Fn(i64)>,
    pub on_toggle_pin: Rc<dyn Fn(i64)>,
    pub on_delete: Rc<dyn Fn(i64)>,
    pub on_clear_unpinned: Rc<dyn Fn()>,
}

/// Reusable clipboard history view sharing Style B cards and header controls
/// for embedding inside Koe's sidebar page.
pub struct ClipboardHistoryView {
    root: gtk4::Box,
    header_icon: gtk4::Image,
    clear_btn: gtk4::Button,
    pinned_label: gtk4::Label,
    pinned_list: gtk4::Box,
    recent_label: gtk4::Label,
    recent_list: gtk4::Box,
    empty_label: gtk4::Label,
    callbacks: HistoryViewCallbacks,
    cards: RefCell<Vec<CardHandles>>,
    thumbnail_cache: RefCell<ThumbnailCache>,
    theme_sync: RefCell<Option<ThemeSyncHandle>>,
}

impl ClipboardHistoryView {
    pub fn new(callbacks: HistoryViewCallbacks) -> Rc<Self> {
        Self::build(callbacks, true)
    }

    /// Creates an inline history view without an internal `ScrolledWindow`,
    /// intended for embedding inside a single unified scrollable page (such as
    /// Koe's "历史剪贴板" page) so settings and history scroll together cleanly.
    pub fn new_inline(callbacks: HistoryViewCallbacks) -> Rc<Self> {
        Self::build(callbacks, false)
    }

    fn build(callbacks: HistoryViewCallbacks, internal_scroll: bool) -> Rc<Self> {
        ensure_css_loaded();

        let style_manager = adw::StyleManager::default();
        let is_dark = style_manager.is_dark();

        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(12)
            .hexpand(true)
            .vexpand(internal_scroll)
            .css_classes(["koe-clip-history-view"])
            .build();
        if !internal_scroll {
            root.add_css_class("inline");
        }
        apply_theme_class(&root, is_dark);

        let header = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(8)
            .valign(gtk4::Align::Center)
            .css_classes(["koe-clip-header"])
            .build();

        let header_icon = image_from_svg(HEADER_STACK_SVG, header_icon_color(is_dark), 18);
        header_icon.set_valign(gtk4::Align::Center);

        let title = gtk4::Label::builder()
            .label("剪贴板")
            .xalign(0.0)
            .hexpand(true)
            .valign(gtk4::Align::Center)
            .css_classes(["koe-clip-title"])
            .build();

        let clear_btn = gtk4::Button::builder()
            .label("全部清除")
            .sensitive(false)
            .valign(gtk4::Align::Center)
            .css_classes(["koe-clip-clear-btn"])
            .build();
        {
            let on_clear = callbacks.on_clear_unpinned.clone();
            clear_btn.connect_clicked(move |_| (on_clear)());
        }

        header.append(&header_icon);
        header.append(&title);
        header.append(&clear_btn);

        let pinned_label = gtk4::Label::builder()
            .label("已固定")
            .xalign(0.0)
            .visible(false)
            .css_classes(["koe-clip-section-title"])
            .build();
        let pinned_list = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .visible(false)
            .build();

        let recent_label = gtk4::Label::builder()
            .label("最近")
            .xalign(0.0)
            .visible(false)
            .css_classes(["koe-clip-section-title"])
            .build();
        let recent_list = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(8)
            .visible(false)
            .build();

        let empty_label = gtk4::Label::builder()
            .label("剪贴板为空")
            .halign(gtk4::Align::Center)
            .valign(gtk4::Align::Center)
            .vexpand(true)
            .css_classes(["koe-clip-empty"])
            .build();

        let content_box = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .vexpand(internal_scroll)
            .hexpand(true)
            .build();
        content_box.append(&pinned_label);
        content_box.append(&pinned_list);
        content_box.append(&recent_label);
        content_box.append(&recent_list);
        content_box.append(&empty_label);

        root.append(&header);
        if internal_scroll {
            let scroller = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .vscrollbar_policy(gtk4::PolicyType::Automatic)
                .propagate_natural_width(false)
                .propagate_natural_height(false)
                .vexpand(true)
                .hexpand(true)
                .child(&content_box)
                .css_classes(["koe-clip-scroll"])
                .build();
            root.append(&scroller);
        } else {
            root.append(&content_box);
        }

        let view = Rc::new(Self {
            root,
            header_icon,
            clear_btn,
            pinned_label,
            pinned_list,
            recent_label,
            recent_list,
            empty_label,
            callbacks,
            cards: RefCell::new(Vec::new()),
            thumbnail_cache: RefCell::new(ThumbnailCache::for_history()),
            theme_sync: RefCell::new(None),
        });

        view.connect_theme_sync(&style_manager);
        view
    }

    fn connect_theme_sync(self: &Rc<Self>, style_manager: &adw::StyleManager) {
        let weak = Rc::downgrade(self);
        let handle = ThemeSyncHandle::connect(style_manager, move |mgr| {
            let Some(view) = weak.upgrade() else {
                return;
            };
            let is_dark = mgr.is_dark();
            apply_theme_class(&view.root, is_dark);
            update_image_svg(
                &view.header_icon,
                HEADER_STACK_SVG,
                header_icon_color(is_dark),
            );
            for card in view.cards.borrow().iter() {
                card.update_theme(mgr);
            }
        });

        *self.theme_sync.borrow_mut() = Some(handle);
    }

    pub fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub fn set_items(&self, grouped: &GroupedItems) {
        clear_box_children(&self.pinned_list);
        clear_box_children(&self.recent_list);

        let style_manager = adw::StyleManager::default();
        let mut cache = self.thumbnail_cache.borrow_mut();
        let card_callbacks = CardCallbacks {
            on_activate: self.callbacks.on_activate.clone(),
            on_toggle_pin: self.callbacks.on_toggle_pin.clone(),
            on_delete: self.callbacks.on_delete.clone(),
        };

        let mut new_cards = Vec::with_capacity(grouped.pinned.len() + grouped.recent.len());

        for item in &grouped.pinned {
            let card = build_card(
                item,
                &style_manager,
                &mut cache,
                true,
                CardPresentation::ExpandedHistory,
                &card_callbacks,
            );
            self.pinned_list.append(&card.root);
            new_cards.push(card);
        }
        for item in &grouped.recent {
            let card = build_card(
                item,
                &style_manager,
                &mut cache,
                true,
                CardPresentation::ExpandedHistory,
                &card_callbacks,
            );
            self.recent_list.append(&card.root);
            new_cards.push(card);
        }
        drop(cache);

        let has_pinned = !grouped.pinned.is_empty();
        let has_recent = !grouped.recent.is_empty();
        self.pinned_label.set_visible(has_pinned);
        self.pinned_list.set_visible(has_pinned);
        self.recent_label.set_visible(has_recent);
        self.recent_list.set_visible(has_recent);
        self.empty_label.set_visible(!has_pinned && !has_recent);
        self.clear_btn.set_sensitive(has_recent);

        *self.cards.borrow_mut() = new_cards;
    }
}

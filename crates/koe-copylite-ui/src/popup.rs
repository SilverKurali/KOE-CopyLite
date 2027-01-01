use std::cell::RefCell;
use std::rc::Rc;

use gtk4::{gdk, glib, prelude::*};
use koe_copylite_core::{GroupedItems, POPUP_HEIGHT, POPUP_WIDTH};
use libadwaita as adw;

use crate::assets::{HEADER_STACK_SVG, header_icon_color, image_from_svg, update_image_svg};
use crate::card::{CardCallbacks, CardHandles, CardPresentation, build_card};
use crate::lifecycle::{NavigationState, PopupLifecycleGuard};
use crate::thumbnail::ThumbnailCache;
use crate::{ThemeSyncHandle, apply_theme_class, ensure_css_loaded};

#[derive(Clone)]
pub struct PopupCallbacks {
    pub on_activate: Rc<dyn Fn(i64)>,
    pub on_toggle_pin: Rc<dyn Fn(i64)>,
    pub on_delete: Rc<dyn Fn(i64)>,
    pub on_clear_unpinned: Rc<dyn Fn()>,
    pub on_dismiss: Rc<dyn Fn()>,
}

pub struct ClipboardPopupWindow {
    window: gtk4::Window,
    shell: gtk4::Box,
    header_icon: gtk4::Image,
    clear_btn: gtk4::Button,
    scroller: gtk4::ScrolledWindow,
    content_box: gtk4::Box,
    pinned_label: gtk4::Label,
    pinned_list: gtk4::Box,
    recent_label: gtk4::Label,
    recent_list: gtk4::Box,
    empty_label: gtk4::Label,
    callbacks: PopupCallbacks,
    cards: RefCell<Vec<CardHandles>>,
    thumbnail_cache: RefCell<ThumbnailCache>,
    nav: RefCell<NavigationState>,
    guard: Rc<RefCell<PopupLifecycleGuard>>,
    theme_sync: RefCell<Option<ThemeSyncHandle>>,
}

impl ClipboardPopupWindow {
    pub fn new(
        app: &adw::Application,
        title_wm_role: &str,
        callbacks: PopupCallbacks,
    ) -> Rc<Self> {
        ensure_css_loaded();

        let style_manager = adw::StyleManager::default();
        let is_dark = style_manager.is_dark();

        let window = gtk4::Window::builder()
            .application(app)
            .title(title_wm_role)
            .default_width(POPUP_WIDTH)
            .default_height(POPUP_HEIGHT)
            .resizable(false)
            .decorated(false)
            .css_classes(["koe-clip-popup-window"])
            .build();

        let shell = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .vexpand(true)
            .hexpand(true)
            .css_classes(["koe-clip-shell"])
            .build();
        apply_theme_class(&shell, is_dark);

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
            .focusable(false)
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
            .spacing(8)
            .vexpand(true)
            .hexpand(true)
            .build();
        content_box.append(&pinned_label);
        content_box.append(&pinned_list);
        content_box.append(&recent_label);
        content_box.append(&recent_list);
        content_box.append(&empty_label);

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

        shell.append(&header);
        shell.append(&scroller);
        window.set_child(Some(&shell));

        let guard = Rc::new(RefCell::new(PopupLifecycleGuard::new()));
        let popup = Rc::new(Self {
            window,
            shell,
            header_icon,
            clear_btn,
            scroller,
            content_box,
            pinned_label,
            pinned_list,
            recent_label,
            recent_list,
            empty_label,
            callbacks,
            cards: RefCell::new(Vec::new()),
            thumbnail_cache: RefCell::new(ThumbnailCache::new()),
            nav: RefCell::new(NavigationState::new()),
            guard,
            theme_sync: RefCell::new(None),
        });

        popup.connect_lifecycle();
        popup.connect_keyboard();
        popup.connect_theme_sync(&style_manager);

        popup
    }

    fn connect_lifecycle(&self) {
        {
            let on_dismiss = self.callbacks.on_dismiss.clone();
            self.window.connect_close_request(move |win| {
                win.set_visible(false);
                (on_dismiss)();
                glib::Propagation::Stop
            });
        }
        {
            let guard = self.guard.clone();
            let on_dismiss = self.callbacks.on_dismiss.clone();
            self.window.connect_is_active_notify(move |win| {
                if !win.is_active() && win.is_visible() && guard.borrow().should_hide_on_blur() {
                    win.set_visible(false);
                    (on_dismiss)();
                }
            });
        }
    }

    fn connect_keyboard(self: &Rc<Self>) {
        let controller = gtk4::EventControllerKey::new();
        controller.set_propagation_phase(gtk4::PropagationPhase::Capture);

        let weak = Rc::downgrade(self);
        controller.connect_key_pressed(move |_, key, _, _| {
            let Some(popup) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            match key {
                gdk::Key::Up => {
                    popup.move_selection(false);
                    glib::Propagation::Stop
                }
                gdk::Key::Down => {
                    popup.move_selection(true);
                    glib::Propagation::Stop
                }
                gdk::Key::Return | gdk::Key::KP_Enter => {
                    if let Some(id) = popup.selected_item_id() {
                        let cb = popup.callbacks.on_activate.clone();
                        cb(id);
                    }
                    glib::Propagation::Stop
                }
                gdk::Key::Delete => {
                    if let Some(id) = popup.selected_item_id() {
                        let cb = popup.callbacks.on_delete.clone();
                        cb(id);
                    }
                    glib::Propagation::Stop
                }
                gdk::Key::Escape => {
                    popup.window.set_visible(false);
                    let cb = popup.callbacks.on_dismiss.clone();
                    cb();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });

        self.window.add_controller(controller);
    }

    fn connect_theme_sync(self: &Rc<Self>, style_manager: &adw::StyleManager) {
        let weak = Rc::downgrade(self);
        let handle = ThemeSyncHandle::connect(style_manager, move |mgr| {
            let Some(popup) = weak.upgrade() else {
                return;
            };
            let is_dark = mgr.is_dark();
            apply_theme_class(&popup.shell, is_dark);
            update_image_svg(
                &popup.header_icon,
                HEADER_STACK_SVG,
                header_icon_color(is_dark),
            );
            for card in popup.cards.borrow().iter() {
                card.update_theme(mgr);
            }
        });

        *self.theme_sync.borrow_mut() = Some(handle);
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
                false,
                CardPresentation::CompactPopup,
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
                false,
                CardPresentation::CompactPopup,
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

        let total = new_cards.len();
        *self.cards.borrow_mut() = new_cards;
        self.nav.borrow_mut().set_total(total);
        self.sync_focus_styles();
    }

    pub fn show_popup(&self) {
        self.guard.borrow_mut().mark_shown();
        self.nav.borrow_mut().reset_to_top();
        self.sync_focus_styles();
        self.scroller.vadjustment().set_value(0.0);
        self.window.present();
    }

    pub fn hide_popup(&self) {
        self.window.set_visible(false);
    }

    pub fn is_visible(&self) -> bool {
        self.window.is_visible()
    }

    pub fn window(&self) -> &gtk4::Window {
        &self.window
    }

    fn selected_item_id(&self) -> Option<i64> {
        let idx = self.nav.borrow().selected()?;
        self.cards.borrow().get(idx).map(|card| card.item_id)
    }

    fn move_selection(&self, down: bool) {
        let selected = {
            let mut nav = self.nav.borrow_mut();
            if down { nav.move_down() } else { nav.move_up() }
        };
        self.sync_focus_styles();
        if let Some(idx) = selected {
            self.scroll_card_into_view(idx);
        }
    }

    fn sync_focus_styles(&self) {
        let selected = self.nav.borrow().selected();
        for (idx, card) in self.cards.borrow().iter().enumerate() {
            card.set_focused(selected == Some(idx));
        }
    }

    fn scroll_card_into_view(&self, idx: usize) {
        let cards = self.cards.borrow();
        let Some(card) = cards.get(idx) else {
            return;
        };
        if let Some(bounds) = card.root.compute_bounds(&self.content_box) {
            let adj = self.scroller.vadjustment();
            let top = f64::from(bounds.y());
            let bottom = top + f64::from(bounds.height());
            let view_top = adj.value();
            let view_bottom = view_top + adj.page_size();
            if top < view_top {
                adj.set_value(top);
            } else if bottom > view_bottom && adj.page_size() > 0.0 {
                adj.set_value((bottom - adj.page_size()).max(0.0));
            }
        }
    }
}

pub(crate) fn clear_box_children(container: &gtk4::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

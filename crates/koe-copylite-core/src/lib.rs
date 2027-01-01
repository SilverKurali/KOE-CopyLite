pub mod model;
pub mod placement;
#[cfg(feature = "portal")]
pub mod portal_shortcuts;
pub mod protocol;
pub mod store;
pub mod suppress;

pub use model::{
    ClipboardContent, ClipboardItem, CoreError, DEFAULT_MAX_UNPINNED, GroupedItems,
    MAX_IMAGE_BYTES, MAX_PREVIEW_CHARS, MAX_TEXT_BYTES, NativePopupItem, NativePopupPayload,
    RawClipboardPayload, text_preview,
};
pub use placement::{
    POPUP_HEIGHT, POPUP_WIDTH, PlacementInput, PopupCoords, Rect, WORK_AREA_MARGIN,
    compute_popup_position,
};
#[cfg(feature = "portal")]
pub use portal_shortcuts::{
    CLIPBOARD_PREFERRED_TRIGGER, CLIPBOARD_SHORTCUT_DESCRIPTION, CLIPBOARD_SHORTCUT_ID,
    ConfigureAction, PortalShortcutCmd, PortalShortcutEvent, PortalShortcutState,
    decide_configure_action, needs_fresh_session_for_bind, parse_shortcut_list,
    portal_request_path, sanitize_bus_unique_name, spawn_portal_shortcuts_task,
};
pub use protocol::{
    BRIDGE_BUS_NAME, BRIDGE_INTERFACE, BRIDGE_OBJECT_PATH, SENSITIVE_MIME_HINT,
    STANDALONE_BUS_NAME, STANDALONE_OBJECT_PATH, is_terminal_wm_class,
};
pub use store::ClipboardStore;
pub use suppress::{ClipboardSuppressor, DEFAULT_SUPPRESSION_COOLDOWN, SuppressionGuard};

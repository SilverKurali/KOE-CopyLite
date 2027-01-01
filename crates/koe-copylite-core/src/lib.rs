pub mod model;
pub mod placement;
pub mod protocol;
pub mod store;
pub mod suppress;

pub use model::{
    ClipboardContent, ClipboardItem, CoreError, DEFAULT_MAX_UNPINNED, GroupedItems,
    MAX_IMAGE_BYTES, MAX_TEXT_BYTES, RawClipboardPayload, text_preview,
};
pub use placement::{
    POPUP_HEIGHT, POPUP_WIDTH, PlacementInput, PopupCoords, Rect, WORK_AREA_MARGIN,
    compute_popup_position,
};
pub use protocol::{
    BRIDGE_BUS_NAME, BRIDGE_INTERFACE, BRIDGE_OBJECT_PATH, SENSITIVE_MIME_HINT,
    STANDALONE_BUS_NAME, STANDALONE_OBJECT_PATH, is_terminal_wm_class,
    toggle_message_tray_with_super_v, toggle_message_tray_without_super_v,
};
pub use store::ClipboardStore;
pub use suppress::{ClipboardSuppressor, DEFAULT_SUPPRESSION_COOLDOWN, SuppressionGuard};

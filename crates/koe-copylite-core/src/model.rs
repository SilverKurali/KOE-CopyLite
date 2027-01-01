use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MAX_TEXT_BYTES: usize = 1_048_576;
pub const MAX_IMAGE_BYTES: usize = 10_485_760;
pub const MAX_PREVIEW_CHARS: usize = 240;
pub const DEFAULT_MAX_UNPINNED: usize = 50;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid image payload: {0}")]
    InvalidImage(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ClipboardContent {
    Text {
        text: String,
    },
    Image {
        path: PathBuf,
        width: u32,
        height: u32,
        format: String,
        byte_len: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClipboardItem {
    pub id: i64,
    pub content: ClipboardContent,
    pub content_hash: String,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupedItems {
    pub pinned: Vec<ClipboardItem>,
    pub recent: Vec<ClipboardItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativePopupItem {
    pub id: i64,
    pub kind: String,
    pub preview: String,
    pub image_path: Option<String>,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub pinned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativePopupPayload {
    pub pinned: Vec<NativePopupItem>,
    pub recent: Vec<NativePopupItem>,
}

impl NativePopupPayload {
    pub fn from_grouped(grouped: &GroupedItems) -> Self {
        Self {
            pinned: grouped
                .pinned
                .iter()
                .map(NativePopupItem::from_item)
                .collect(),
            recent: grouped
                .recent
                .iter()
                .map(NativePopupItem::from_item)
                .collect(),
        }
    }
}

impl NativePopupItem {
    fn from_item(item: &ClipboardItem) -> Self {
        match &item.content {
            ClipboardContent::Text { text } => Self {
                id: item.id,
                kind: "text".to_owned(),
                preview: text_preview(text),
                image_path: None,
                width: 0,
                height: 0,
                format: String::new(),
                pinned: item.pinned,
            },
            ClipboardContent::Image {
                path,
                width,
                height,
                format,
                ..
            } => Self {
                id: item.id,
                kind: "image".to_owned(),
                preview: String::new(),
                image_path: Some(path.to_string_lossy().into_owned()),
                width: *width,
                height: *height,
                format: format.clone(),
                pinned: item.pinned,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawClipboardPayload {
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

pub fn text_preview(raw: &str) -> String {
    let mut out = String::new();
    let mut char_count = 0usize;
    let mut in_whitespace = false;
    let mut truncated = false;

    for ch in raw.chars() {
        if ch.is_whitespace() {
            if !out.is_empty() {
                in_whitespace = true;
            }
            continue;
        }

        if in_whitespace {
            if char_count >= MAX_PREVIEW_CHARS {
                truncated = true;
                break;
            }
            out.push(' ');
            char_count += 1;
            in_whitespace = false;
        }

        if char_count >= MAX_PREVIEW_CHARS {
            truncated = true;
            break;
        }
        out.push(ch);
        char_count += 1;
    }

    if truncated {
        while out.ends_with(' ') {
            out.pop();
        }
        out.push('…');
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_popup_payload_converts_text_and_image_items() {
        let grouped = GroupedItems {
            pinned: vec![ClipboardItem {
                id: 1,
                content: ClipboardContent::Text {
                    text: "  hello\n\tworld  from   rust ".to_owned(),
                },
                content_hash: "h1".to_owned(),
                pinned: true,
                created_at: 1,
                updated_at: 2,
            }],
            recent: vec![ClipboardItem {
                id: 2,
                content: ClipboardContent::Image {
                    path: PathBuf::from("/tmp/sample shot.png"),
                    width: 640,
                    height: 480,
                    format: "PNG".to_owned(),
                    byte_len: 1234,
                },
                content_hash: "h2".to_owned(),
                pinned: false,
                created_at: 3,
                updated_at: 4,
            }],
        };

        let payload = NativePopupPayload::from_grouped(&grouped);
        assert_eq!(payload.pinned.len(), 1);
        assert_eq!(
            payload.pinned[0],
            NativePopupItem {
                id: 1,
                kind: "text".to_owned(),
                preview: "hello world from rust".to_owned(),
                image_path: None,
                width: 0,
                height: 0,
                format: String::new(),
                pinned: true,
            }
        );

        assert_eq!(payload.recent.len(), 1);
        assert_eq!(
            payload.recent[0],
            NativePopupItem {
                id: 2,
                kind: "image".to_owned(),
                preview: String::new(),
                image_path: Some("/tmp/sample shot.png".to_owned()),
                width: 640,
                height: 480,
                format: "PNG".to_owned(),
                pinned: false,
            }
        );
    }

    #[test]
    fn text_preview_truncates_long_ascii_and_cjk_without_trailing_space() {
        let exact = "a".repeat(MAX_PREVIEW_CHARS);
        assert_eq!(text_preview(&format!("  {exact} \n\t ")), exact);

        let over_ascii = "a".repeat(MAX_PREVIEW_CHARS + 50);
        let preview_ascii = text_preview(&over_ascii);
        assert_eq!(preview_ascii.chars().count(), MAX_PREVIEW_CHARS + 1);
        assert!(preview_ascii.ends_with('…'));

        let over_cjk = "剪".repeat(MAX_PREVIEW_CHARS + 20);
        let preview_cjk = text_preview(&over_cjk);
        assert_eq!(preview_cjk.chars().count(), MAX_PREVIEW_CHARS + 1);
        assert!(preview_cjk.ends_with('…'));

        let space_at_boundary = format!("{} next", "x".repeat(MAX_PREVIEW_CHARS - 1));
        let preview_boundary = text_preview(&space_at_boundary);
        assert!(!preview_boundary.ends_with(" …"));
        assert_eq!(
            preview_boundary,
            format!("{}…", "x".repeat(MAX_PREVIEW_CHARS - 1))
        );
    }
}

use std::collections::{HashMap, VecDeque};
use std::path::Path;

use gtk4::{gdk, gdk_pixbuf, glib};
use tracing::warn;

/// 2x HiDPI width for cards inside the 356px popup (and reasonable sidebar preview width).
pub const THUMB_BOX_WIDTH: u32 = 640;
/// 2x HiDPI height for the 60px image strip.
pub const THUMB_BOX_HEIGHT: u32 = 120;
/// Upper bound on either decoded thumbnail dimension to limit memory for extreme aspect ratios.
pub const THUMB_MAX_DIM: u32 = 1024;
/// 2x HiDPI width for full uncropped previews in the expanded history page.
pub const HISTORY_THUMB_BOX_WIDTH: u32 = 1280;
/// 2x HiDPI height for full uncropped previews in the expanded history page.
pub const HISTORY_THUMB_BOX_HEIGHT: u32 = 720;
/// Upper bound on either decoded history preview dimension.
pub const HISTORY_THUMB_MAX_DIM: u32 = 1440;
/// Bounded LRU capacity covering default 50 unpinned items plus pinned entries.
pub const THUMBNAIL_CACHE_CAPACITY: usize = 64;

/// Computes the target `(width, height)` for `Pixbuf::from_file_at_scale(..., true)`
/// sized cleanly for a `ContentFit::Cover` 2x HiDPI strip without upscaling or
/// allocating huge buffers for extreme aspect-ratio screenshots.
pub fn thumbnail_decode_size(src_w: u32, src_h: u32) -> (i32, i32) {
    if src_w == 0 || src_h == 0 {
        return (THUMB_BOX_WIDTH as i32, (THUMB_BOX_HEIGHT * 2) as i32);
    }

    let cover_scale = (f64::from(THUMB_BOX_WIDTH) / f64::from(src_w))
        .max(f64::from(THUMB_BOX_HEIGHT) / f64::from(src_h))
        .min(1.0);
    let max_side_scale = f64::from(THUMB_MAX_DIM) / f64::from(src_w.max(src_h));
    let scale = cover_scale.min(max_side_scale).min(1.0);

    let tw = ((f64::from(src_w) * scale).round() as i32).max(1);
    let th = ((f64::from(src_h) * scale).round() as i32).max(1);
    (tw, th)
}

/// Computes the target `(width, height)` for `ContentFit::Contain` previews in
/// the expanded history view so full screenshots stay sharp on HiDPI displays.
pub fn history_thumbnail_decode_size(src_w: u32, src_h: u32) -> (i32, i32) {
    if src_w == 0 || src_h == 0 {
        return (
            HISTORY_THUMB_BOX_WIDTH as i32,
            HISTORY_THUMB_BOX_HEIGHT as i32,
        );
    }

    let contain_scale = (f64::from(HISTORY_THUMB_BOX_WIDTH) / f64::from(src_w))
        .min(f64::from(HISTORY_THUMB_BOX_HEIGHT) / f64::from(src_h))
        .min(1.0);
    let max_side_scale = f64::from(HISTORY_THUMB_MAX_DIM) / f64::from(src_w.max(src_h));
    let scale = contain_scale.min(max_side_scale).min(1.0);

    let tw = ((f64::from(src_w) * scale).round() as i32).max(1);
    let th = ((f64::from(src_h) * scale).round() as i32).max(1);
    (tw, th)
}

pub(crate) fn thumbnail_cache_key(content_hash: &str, path: &Path) -> String {
    format!("{content_hash}\0{}", path.display())
}

/// Simple bounded LRU cache with O(1) lookup and deterministic eviction order.
#[derive(Debug)]
pub struct BoundedCache<V> {
    capacity: usize,
    entries: HashMap<String, V>,
    order: VecDeque<String>, // front = least recently used, back = most recently used
}

impl<V> BoundedCache<V> {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            entries: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn get(&mut self, key: &str) -> Option<&V> {
        if !self.entries.contains_key(key) {
            return None;
        }
        self.touch(key);
        self.entries.get(key)
    }

    pub fn insert(&mut self, key: String, value: V) {
        if self.capacity == 0 {
            return;
        }
        if self.entries.contains_key(&key) {
            self.entries.insert(key.clone(), value);
            self.touch(&key);
            return;
        }
        while self.entries.len() >= self.capacity {
            if let Some(evicted) = self.order.pop_front() {
                self.entries.remove(&evicted);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, value);
    }

    fn touch(&mut self, key: &str) {
        if let Some(pos) = self.order.iter().position(|k| k == key)
            && let Some(k) = self.order.remove(pos)
        {
            self.order.push_back(k);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ThumbnailMode {
    CompactPopup,
    ExpandedHistory,
}

pub(crate) struct ThumbnailCache {
    inner: BoundedCache<gdk::Texture>,
    mode: ThumbnailMode,
}

impl Default for ThumbnailCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ThumbnailCache {
    pub fn new() -> Self {
        Self {
            inner: BoundedCache::new(THUMBNAIL_CACHE_CAPACITY),
            mode: ThumbnailMode::CompactPopup,
        }
    }

    pub fn for_history() -> Self {
        Self {
            inner: BoundedCache::new(THUMBNAIL_CACHE_CAPACITY),
            mode: ThumbnailMode::ExpandedHistory,
        }
    }

    pub fn load_or_get(
        &mut self,
        content_hash: &str,
        path: &Path,
        src_w: u32,
        src_h: u32,
    ) -> Option<gdk::Texture> {
        let key = thumbnail_cache_key(content_hash, path);
        if let Some(texture) = self.inner.get(&key) {
            return Some(texture.clone());
        }
        match decode_thumbnail_texture(path, src_w, src_h, self.mode) {
            Ok(texture) => {
                self.inner.insert(key, texture.clone());
                Some(texture)
            }
            Err(err) => {
                warn!(
                    path = %path.display(),
                    ?err,
                    "failed to decode clipboard image thumbnail"
                );
                None
            }
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.inner.len()
    }
}

fn decode_thumbnail_texture(
    path: &Path,
    src_w: u32,
    src_h: u32,
    mode: ThumbnailMode,
) -> Result<gdk::Texture, glib::Error> {
    let (target_w, target_h) = match mode {
        ThumbnailMode::CompactPopup => thumbnail_decode_size(src_w, src_h),
        ThumbnailMode::ExpandedHistory => history_thumbnail_decode_size(src_w, src_h),
    };
    let pixbuf = gdk_pixbuf::Pixbuf::from_file_at_scale(path, target_w, target_h, true)?;
    Ok(gdk::Texture::for_pixbuf(&pixbuf))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk4::prelude::TextureExt;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_path(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "koe-copylite-ui-{}-{nanos}-{name}",
            std::process::id()
        ))
    }

    #[test]
    fn thumbnail_decode_size_downscales_and_caps_extremes_without_upscaling() {
        assert_eq!(thumbnail_decode_size(1920, 1080), (640, 360));
        assert_eq!(thumbnail_decode_size(3840, 2160), (640, 360));
        assert_eq!(thumbnail_decode_size(200, 100), (200, 100));
        assert_eq!(thumbnail_decode_size(400, 4000), (102, 1024));
        assert_eq!(thumbnail_decode_size(5000, 300), (1024, 61));
        assert_eq!(thumbnail_decode_size(0, 0), (640, 240));
    }

    #[test]
    fn history_thumbnail_decode_size_preserves_full_image_at_hidpi() {
        assert_eq!(history_thumbnail_decode_size(1920, 1080), (1280, 720));
        assert_eq!(history_thumbnail_decode_size(1285, 786), (1177, 720));
        assert_eq!(history_thumbnail_decode_size(600, 400), (600, 400));
        assert_eq!(history_thumbnail_decode_size(0, 0), (1280, 720));
    }

    #[test]
    fn bounded_cache_evicts_lru_and_promotes_on_get() {
        let mut cache = BoundedCache::new(2);
        cache.insert("a".to_owned(), 1);
        cache.insert("b".to_owned(), 2);
        assert_eq!(cache.len(), 2);

        // Accessing "a" makes "b" the least recently used entry.
        assert_eq!(cache.get("a"), Some(&1));
        cache.insert("c".to_owned(), 3);
        assert_eq!(cache.len(), 2);
        assert!(cache.contains_key("a"));
        assert!(!cache.contains_key("b"));
        assert!(cache.contains_key("c"));

        // Updating existing key keeps length bounded and refreshes recency.
        cache.insert("a".to_owned(), 10);
        cache.insert("d".to_owned(), 4);
        assert_eq!(cache.get("a"), Some(&10));
        assert!(!cache.contains_key("c"));
        assert!(cache.contains_key("d"));
    }

    #[test]
    fn bounded_cache_zero_capacity_stores_nothing() {
        let mut cache = BoundedCache::new(0);
        cache.insert("a".to_owned(), 1);
        assert!(cache.is_empty());
        assert_eq!(cache.get("a"), None);
    }

    #[test]
    fn thumbnail_cache_downscales_reuses_and_skips_caching_errors() {
        let valid_path = unique_temp_path("large.png");
        let corrupt_path = unique_temp_path("corrupt.png");
        let missing_path = unique_temp_path("missing.png");

        let pixbuf = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, 1600, 900)
            .expect("pixbuf");
        pixbuf
            .savev(&valid_path, "png", &[])
            .expect("write test png");
        fs::write(&corrupt_path, b"not a valid png image").expect("write corrupt file");

        let mut cache = ThumbnailCache::new();

        let first = cache
            .load_or_get("hash-large", &valid_path, 1600, 900)
            .expect("valid thumbnail should decode");
        assert_eq!((first.width(), first.height()), (640, 360));
        assert_eq!(cache.len(), 1);

        // Removing the underlying file still serves the cached texture on hit.
        let _ = fs::remove_file(&valid_path);
        let second = cache
            .load_or_get("hash-large", &valid_path, 1600, 900)
            .expect("cached thumbnail should hit after file removal");
        assert_eq!((second.width(), second.height()), (640, 360));
        assert_eq!(cache.len(), 1);

        // Missing and corrupt files return None and are never cached.
        assert!(
            cache
                .load_or_get("hash-missing", &missing_path, 100, 100)
                .is_none()
        );
        assert!(
            cache
                .load_or_get("hash-corrupt", &corrupt_path, 100, 100)
                .is_none()
        );
        assert_eq!(cache.len(), 1);

        let _ = fs::remove_file(&corrupt_path);
    }
}

use std::time::{Duration, Instant};

use koe_copylite_core::GroupedItems;

/// Grace period after presenting the popup during which compositor focus handoff
/// blur notifications are ignored so the popup never immediately self-dismisses.
pub const BLUR_HIDE_GRACE: Duration = Duration::from_millis(150);

#[derive(Debug, Clone)]
pub struct PopupLifecycleGuard {
    shown_at: Option<Instant>,
    grace_period: Duration,
}

impl Default for PopupLifecycleGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl PopupLifecycleGuard {
    pub fn new() -> Self {
        Self {
            shown_at: None,
            grace_period: BLUR_HIDE_GRACE,
        }
    }

    pub fn with_grace_period(grace_period: Duration) -> Self {
        Self {
            shown_at: None,
            grace_period,
        }
    }

    pub fn mark_shown(&mut self) {
        self.mark_shown_at(Instant::now());
    }

    pub fn mark_shown_at(&mut self, now: Instant) {
        self.shown_at = Some(now);
    }

    /// Returns `true` when focus loss should hide the popup.
    /// Before `mark_shown` is called, no grace window is active so this returns `true`.
    pub fn should_hide_on_blur(&self) -> bool {
        self.should_hide_on_blur_at(Instant::now())
    }

    pub fn should_hide_on_blur_at(&self, now: Instant) -> bool {
        match self.shown_at {
            Some(shown) => now.saturating_duration_since(shown) >= self.grace_period,
            None => true,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct NavigationState {
    total: usize,
    selected: Option<usize>,
}

impl NavigationState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn total(&self) -> usize {
        self.total
    }

    pub fn set_total(&mut self, total: usize) {
        self.total = total;
        self.selected = if total == 0 {
            None
        } else {
            Some(self.selected.unwrap_or(0).min(total - 1))
        };
    }

    pub fn reset_to_top(&mut self) {
        self.selected = (self.total > 0).then_some(0);
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn move_up(&mut self) -> Option<usize> {
        if self.total == 0 {
            self.selected = None;
            return None;
        }
        let next = self.selected.unwrap_or(0).saturating_sub(1);
        self.selected = Some(next);
        Some(next)
    }

    pub fn move_down(&mut self) -> Option<usize> {
        if self.total == 0 {
            self.selected = None;
            return None;
        }
        let max_idx = self.total - 1;
        let next = match self.selected {
            Some(idx) => (idx + 1).min(max_idx),
            None => 0,
        };
        self.selected = Some(next);
        Some(next)
    }
}

pub fn flattened_item_ids(grouped: &GroupedItems) -> Vec<i64> {
    grouped
        .pinned
        .iter()
        .chain(grouped.recent.iter())
        .map(|item| item.id)
        .collect()
}

pub fn item_id_at(grouped: &GroupedItems, index: usize) -> Option<i64> {
    grouped
        .pinned
        .iter()
        .chain(grouped.recent.iter())
        .nth(index)
        .map(|item| item.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use koe_copylite_core::{ClipboardContent, ClipboardItem};

    fn text_item(id: i64, pinned: bool) -> ClipboardItem {
        ClipboardItem {
            id,
            content: ClipboardContent::Text {
                text: format!("item {id}"),
            },
            content_hash: format!("hash-{id}"),
            pinned,
            created_at: id,
            updated_at: id,
        }
    }

    #[test]
    fn blur_guard_suppresses_within_150ms_and_allows_after() {
        let mut guard = PopupLifecycleGuard::new();
        let t0 = Instant::now();
        guard.mark_shown_at(t0);

        assert!(!guard.should_hide_on_blur_at(t0));
        assert!(!guard.should_hide_on_blur_at(t0 + Duration::from_millis(50)));
        assert!(!guard.should_hide_on_blur_at(t0 + Duration::from_millis(149)));
        assert!(guard.should_hide_on_blur_at(t0 + Duration::from_millis(150)));
        assert!(guard.should_hide_on_blur_at(t0 + Duration::from_millis(500)));
    }

    #[test]
    fn blur_guard_before_mark_shown_allows_hide() {
        let guard = PopupLifecycleGuard::new();
        assert!(guard.should_hide_on_blur());
    }

    #[test]
    fn navigation_moves_across_pinned_and_recent_and_clamps() {
        let grouped = GroupedItems {
            pinned: vec![text_item(10, true), text_item(11, true)],
            recent: vec![text_item(20, false), text_item(21, false)],
        };
        assert_eq!(flattened_item_ids(&grouped), vec![10, 11, 20, 21]);

        let mut nav = NavigationState::new();
        nav.set_total(flattened_item_ids(&grouped).len());
        assert_eq!(nav.selected(), Some(0));
        assert_eq!(item_id_at(&grouped, 0), Some(10));

        // Clamp at top
        assert_eq!(nav.move_up(), Some(0));
        // Traverse pinned -> recent boundary
        assert_eq!(nav.move_down(), Some(1));
        assert_eq!(nav.move_down(), Some(2));
        assert_eq!(item_id_at(&grouped, 2), Some(20));
        assert_eq!(nav.move_down(), Some(3));
        // Clamp at bottom
        assert_eq!(nav.move_down(), Some(3));
        assert_eq!(item_id_at(&grouped, 3), Some(21));
        // Move back up across recent -> pinned boundary
        assert_eq!(nav.move_up(), Some(2));
        assert_eq!(nav.move_up(), Some(1));
        assert_eq!(item_id_at(&grouped, 1), Some(11));

        // Shrinking list clamps selection
        nav.set_total(1);
        assert_eq!(nav.selected(), Some(0));

        // Emptying list clears selection
        nav.set_total(0);
        assert_eq!(nav.selected(), None);
        assert_eq!(nav.move_down(), None);
        assert_eq!(nav.move_up(), None);
    }

    #[test]
    fn reset_to_top_selects_first_when_non_empty() {
        let mut nav = NavigationState::new();
        nav.reset_to_top();
        assert_eq!(nav.selected(), None);

        nav.set_total(3);
        nav.move_down();
        nav.move_down();
        assert_eq!(nav.selected(), Some(2));

        nav.reset_to_top();
        assert_eq!(nav.selected(), Some(0));
    }
}

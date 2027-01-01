use serde::{Deserialize, Serialize};

pub const POPUP_WIDTH: i32 = 356;
pub const POPUP_HEIGHT: i32 = 420;
pub const WORK_AREA_MARGIN: i32 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacementInput {
    pub focused_window: Option<Rect>,
    pub pointer: (i32, i32),
    pub work_area: Rect,
    pub popup_size: (i32, i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PopupCoords {
    pub x: i32,
    pub y: i32,
}

const WINDOW_GAP: i32 = 10;
const POINTER_GAP: i32 = 14;
const POINTER_EDGE_INSET: i32 = 40;

pub fn compute_popup_position(input: PlacementInput) -> PopupCoords {
    let ma = input.work_area;
    let (px, py) = input.pointer;
    let (pw, ph) = input.popup_size;

    let min_x = ma.x + WORK_AREA_MARGIN;
    let max_x = (ma.x + ma.width - pw - WORK_AREA_MARGIN).max(min_x);
    let min_y = ma.y + WORK_AREA_MARGIN;
    let max_y = (ma.y + ma.height - ph - WORK_AREA_MARGIN).max(min_y);
    let ma_bottom = ma.y + ma.height - WORK_AREA_MARGIN;

    let (raw_x, raw_y) = match input.focused_window {
        Some(win) if win.width > 0 && win.height > 0 => {
            let x = if win.width >= pw && px >= win.x && px <= win.x + win.width {
                let win_min_x = win.x + WORK_AREA_MARGIN;
                let win_max_x = win.x + win.width - pw - WORK_AREA_MARGIN;
                if win_min_x <= win_max_x {
                    (px - pw / 2).clamp(win_min_x, win_max_x)
                } else {
                    win.x + (win.width - pw) / 2
                }
            } else {
                win.x + (win.width - pw) / 2
            };

            let is_compact = win.height <= (ma.height * 6) / 10;
            let pointer_in_win =
                px >= win.x && px <= win.x + win.width && py >= win.y && py <= win.y + win.height;

            let y = if is_compact && !pointer_in_win {
                let below = win.y + win.height + WINDOW_GAP;
                let above = win.y - ph - WINDOW_GAP;
                if below + ph <= ma_bottom {
                    below
                } else if above >= min_y {
                    above
                } else {
                    below
                }
            } else {
                let ay_min = win.y + POINTER_EDGE_INSET;
                let ay_max = win.y + win.height - POINTER_EDGE_INSET;
                let ay = if ay_min <= ay_max {
                    py.clamp(ay_min, ay_max)
                } else {
                    win.y + win.height / 2
                };
                let below = ay + POINTER_GAP;
                let above = ay - ph - POINTER_GAP;
                if below + ph <= ma_bottom {
                    below
                } else if above >= min_y {
                    above
                } else {
                    below
                }
            };

            (x, y)
        }
        _ => {
            let x = px - pw / 2;
            let below = py + POINTER_GAP;
            let above = py - ph - POINTER_GAP;
            let y = if below + ph <= ma_bottom {
                below
            } else if above >= min_y {
                above
            } else {
                below
            };
            (x, y)
        }
    };

    PopupCoords {
        x: raw_x.clamp(min_x, max_x),
        y: raw_y.clamp(min_y, max_y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: Rect = Rect {
        x: 0,
        y: 32,
        width: 1920,
        height: 1048,
    };

    #[test]
    fn constants_match_spec() {
        assert_eq!(POPUP_WIDTH, 356);
        assert_eq!(POPUP_HEIGHT, 420);
        assert_eq!(WORK_AREA_MARGIN, 12);
    }

    #[test]
    fn compact_window_places_below() {
        let coords = compute_popup_position(PlacementInput {
            focused_window: Some(Rect {
                x: 400,
                y: 200,
                width: 600,
                height: 300,
            }),
            pointer: (100, 100),
            work_area: PRIMARY,
            popup_size: (POPUP_WIDTH, POPUP_HEIGHT),
        });
        assert_eq!(coords, PopupCoords { x: 522, y: 510 });
    }

    #[test]
    fn compact_window_near_bottom_flips_above() {
        let coords = compute_popup_position(PlacementInput {
            focused_window: Some(Rect {
                x: 400,
                y: 700,
                width: 600,
                height: 300,
            }),
            pointer: (100, 100),
            work_area: PRIMARY,
            popup_size: (POPUP_WIDTH, POPUP_HEIGHT),
        });
        assert_eq!(coords, PopupCoords { x: 522, y: 270 });
    }

    #[test]
    fn maximized_window_anchors_below_pointer() {
        let coords = compute_popup_position(PlacementInput {
            focused_window: Some(PRIMARY),
            pointer: (800, 300),
            work_area: PRIMARY,
            popup_size: (POPUP_WIDTH, POPUP_HEIGHT),
        });
        assert_eq!(coords, PopupCoords { x: 622, y: 314 });
    }

    #[test]
    fn maximized_window_anchors_above_pointer_near_bottom() {
        let coords = compute_popup_position(PlacementInput {
            focused_window: Some(PRIMARY),
            pointer: (800, 900),
            work_area: PRIMARY,
            popup_size: (POPUP_WIDTH, POPUP_HEIGHT),
        });
        assert_eq!(coords, PopupCoords { x: 622, y: 466 });
    }

    #[test]
    fn secondary_monitor_nonzero_origin_and_clamping() {
        let secondary = Rect {
            x: 1920,
            y: 120,
            width: 1920,
            height: 1080,
        };
        let coords = compute_popup_position(PlacementInput {
            focused_window: Some(Rect {
                x: 1920,
                y: 120,
                width: 500,
                height: 300,
            }),
            pointer: (1925, 130),
            work_area: secondary,
            popup_size: (POPUP_WIDTH, POPUP_HEIGHT),
        });
        assert_eq!(coords.x, 1932);
        // ay = clamp(130, 120 + 40, 120 + 300 - 40) = 160; y = ay + 14 = 174
        assert_eq!(coords.y, 174);
    }

    #[test]
    fn clamps_within_12px_work_area_margins_all_edges() {
        let near_bottom_right = compute_popup_position(PlacementInput {
            focused_window: None,
            pointer: (1915, 1075),
            work_area: PRIMARY,
            popup_size: (POPUP_WIDTH, POPUP_HEIGHT),
        });
        assert_eq!(near_bottom_right.x, PRIMARY.x + PRIMARY.width - POPUP_WIDTH - 12);
        assert!(near_bottom_right.y + POPUP_HEIGHT <= PRIMARY.y + PRIMARY.height - 12);
        assert!(near_bottom_right.y >= PRIMARY.y + 12);

        let near_top_left = compute_popup_position(PlacementInput {
            focused_window: None,
            pointer: (2, 10),
            work_area: PRIMARY,
            popup_size: (POPUP_WIDTH, POPUP_HEIGHT),
        });
        assert_eq!(near_top_left.x, PRIMARY.x + 12);
        assert_eq!(near_top_left.y, PRIMARY.y + 12);
    }

    #[test]
    fn tiny_work_area_does_not_panic() {
        let coords = compute_popup_position(PlacementInput {
            focused_window: Some(Rect {
                x: 0,
                y: 0,
                width: 200,
                height: 200,
            }),
            pointer: (100, 100),
            work_area: Rect {
                x: 0,
                y: 0,
                width: 200,
                height: 200,
            },
            popup_size: (POPUP_WIDTH, POPUP_HEIGHT),
        });
        assert_eq!(coords, PopupCoords { x: 12, y: 12 });
    }
}

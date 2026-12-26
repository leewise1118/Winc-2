use super::*;
use crate::app::workspace::panes::GRIP;

// The left column contains a seven-day calendar. The right column needs
// enough room for the two draft actions, including their side padding.
const SIDE_MIN: [f32; 2] = [204., 246.];
const TWO_COLUMN_MAIN: f32 = 370.;
const THREE_COLUMN_MAIN: f32 = 420.;
const DRAWER_CLEARANCE: f32 = 48.;

/// Use side by side panes when they fit and a drawer in compact windows.
/// The centre stays wide enough to edit a record or inspect a comparison.
pub(super) struct Shell {
    pub left: Option<Rect>,
    pub main: Rect,
    pub right: Option<Rect>,
    pub status: Rect,
    pub floating: bool,
    pub sizes: [f32; 2],
    pub limits: [(f32, f32); 2],
    pub dividers: [Rect; 2],
}

impl Shell {
    pub fn new(window: Rect, navigation: bool, inspector: bool, preferred: [f32; 2]) -> Self {
        let inner = window.inset(ISLAND_MARGIN, 0.);
        let status = Rect::new(
            window.x,
            window.bottom() - STATUS_HEIGHT,
            window.w,
            STATUS_HEIGHT,
        );
        let top = inner.y + ISLAND_MARGIN;
        let body = Rect::new(inner.x, top, inner.w.max(0.), (status.y - top).max(0.));
        // Decide how many panes fit from their minimums, never from a stored
        // preference. A large previous width must not make a pane disappear.
        let minimum = SIDE_MIN[0] + SIDE_MIN[1];
        let fit_both = body.w >= minimum + 2. * ISLAND_GAP + THREE_COLUMN_MAIN;
        let visible = [navigation && (!inspector || fit_both), inspector];
        let both = visible[0] && visible[1];
        let floating = body.w < 650. && (navigation || inspector);
        let room = if floating {
            body.w - DRAWER_CLEARANCE
        } else if both {
            body.w - THREE_COLUMN_MAIN - 2. * ISLAND_GAP
        } else {
            body.w - TWO_COLUMN_MAIN - ISLAND_GAP
        }
        .max(0.);
        let default = [
            (window.w * 0.204).round().clamp(218., 260.),
            (window.w * 0.22).round().clamp(258., 326.),
        ];
        let mut sizes: [f32; 2] = std::array::from_fn(|i| {
            if !visible[i] {
                return 0.;
            }
            let requested = if preferred[i].is_finite() && preferred[i] > 0. {
                preferred[i]
            } else {
                default[i]
            };
            requested.max(SIDE_MIN[i]).min(room)
        });
        if both && sizes[0] + sizes[1] > room {
            // Shrink the flexible portion of both widths on window resize.
            // The original preferences remain intact for the next larger frame.
            let flexible = room - minimum;
            let share = (sizes[0] - SIDE_MIN[0]) / (sizes[0] + sizes[1] - minimum);
            sizes[0] = SIDE_MIN[0] + (flexible * share).round().min(flexible);
            sizes[1] = room - sizes[0];
        }
        let limits = std::array::from_fn(|i| {
            if !visible[i] {
                return (0., 0.);
            }
            let min = SIDE_MIN[i].min(room);
            (min, (room - sizes[1 - i]).max(min))
        });
        let left = visible[0].then(|| Rect::new(body.x, top, sizes[0], body.h));
        let right = visible[1].then(|| Rect::new(body.right() - sizes[1], top, sizes[1], body.h));
        let mut main = body;
        if !floating {
            if let Some(side) = left {
                main.x = side.right() + ISLAND_GAP;
                main.w -= side.w + ISLAND_GAP;
            }
            if let Some(side) = right {
                main.w -= side.w + ISLAND_GAP;
            }
        }
        let dividers = std::array::from_fn(|i| {
            if limits[i].1 <= limits[i].0 || body.h == 0. {
                return Rect::default();
            }
            let centre = if i == 0 {
                body.x + sizes[0] + ISLAND_GAP * 0.5
            } else {
                body.right() - sizes[1] - ISLAND_GAP * 0.5
            };
            // Include two logical pixels of each card edge. The dispatcher
            // gives a scrollbar thumb priority where the hit regions overlap.
            let width = (1. + 2. * GRIP).max(ISLAND_GAP + 4.);
            Rect::new(centre - width / 2., top, width, body.h)
        });
        Self {
            left,
            main,
            right,
            status,
            floating,
            sizes,
            limits,
            dividers,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_windows_do_not_shrink_the_timeline_to_a_sliver() {
        for width in [360., 480., 720., 960., 1024., 1280., 1920.] {
            let s = Shell::new(Rect::new(0., 0., width, 820.), true, true, [0.; 2]);
            assert!(s.main.w >= 340.);
            assert_eq!(s.main.bottom(), s.status.y);
            if !s.floating {
                assert!(s.main.right() < s.right.unwrap().x);
                if let Some(left) = s.left {
                    assert!(left.right() < s.main.x);
                }
            }
        }
    }

    #[test]
    fn each_grip_moves_only_its_own_boundary_and_stops_at_the_footer() {
        let window = Rect::new(15., 10., 1320., 720.);
        let start = Shell::new(window, true, true, [264., 318.]);
        for (i, widths) in [[344., 318.], [264., 398.]].into_iter().enumerate() {
            let changed = Shell::new(window, true, true, widths);
            assert_eq!(changed.sizes, widths);
            assert_eq!(changed.main.w, start.main.w - 80.);
            assert_eq!(changed.dividers[1 - i].x, start.dividers[1 - i].x);
            let grip = changed.dividers[i];
            assert_eq!(
                grip.x - start.dividers[i].x,
                if i == 0 { 80. } else { -80. }
            );
            assert_eq!(grip.bottom(), changed.status.y);
            assert!(grip.w >= ISLAND_GAP + 4.);
            let edge = if i == 0 {
                changed.left.unwrap().right()
            } else {
                changed.right.unwrap().x
            };
            assert!(grip.contains(edge, window.y + 80.));
            assert!(grip.contains(edge + if i == 0 { -1. } else { 1. }, window.y + 80.));
            assert!(!grip.contains(edge, changed.status.y + 1.));
        }
    }

    #[test]
    fn maximum_width_leaves_the_other_pane_and_the_main_area_usable() {
        let window = Rect::new(0., 0., 1280., 720.);
        let initial = Shell::new(window, true, true, [0.; 2]);
        for i in 0..2 {
            let mut requested = initial.sizes;
            requested[i] = initial.limits[i].1;
            let stretched = Shell::new(window, true, true, requested);
            assert_eq!(stretched.sizes, requested);
            assert_eq!(stretched.main.w, THREE_COLUMN_MAIN);
            assert_eq!(stretched.sizes[1 - i], initial.sizes[1 - i]);
        }
        let narrow = Shell::new(Rect::new(0., 0., 960., 600.), true, true, [600., 680.]);
        assert!(narrow.left.is_some() && narrow.right.is_some());
        assert_eq!(narrow.main.w, THREE_COLUMN_MAIN);
        assert!(narrow.sizes[0] >= SIDE_MIN[0] && narrow.sizes[1] >= SIDE_MIN[1]);
    }

    #[test]
    fn a_hidden_side_has_no_grip_and_an_open_drawer_keeps_a_dismiss_area() {
        let small = Rect::new(0., 0., 420., 300.);
        for i in 0..2 {
            let s = Shell::new(small, i == 0, i == 1, [900., 900.]);
            assert!(s.floating);
            assert_eq!(s.main.w - s.sizes[i], DRAWER_CLEARANCE);
            assert!(s.dividers[i].w > 0.);
            assert_eq!(s.dividers[1 - i].w, 0.);
            assert_eq!(s.limits[1 - i], (0., 0.));
        }
        let closed = Shell::new(small, false, false, [250., 320.]);
        assert!(closed.dividers.iter().all(|r| r.w == 0.));
        assert_eq!(closed.sizes, [0.; 2]);
    }
}

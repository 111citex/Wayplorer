//! Rubber-band selection: dragging from empty space draws a box, and what it touches is
//! selected, as in Explorer and Finder. Ctrl adds to what was selected.

use super::*;

/// A box being dragged out, in the list's own coordinates (scrolling doesn't move them).
pub(super) struct Band {
    start: (f32, f32),
    now: (f32, f32),
    /// What was selected before, kept with Ctrl.
    base: BTreeSet<u32>,
    /// Whether it's been dragged far enough to count, so the click at its end isn't one.
    pub(super) moved: bool,
}

/// The list's padding, on every side.
const PAD: f32 = 4.;

impl Explorer {
    /// How far the list is scrolled down.
    fn scrolled(&self) -> f32 {
        -f32::from(self.scroll.0.borrow().base_handle.offset().y)
    }

    /// A point in the window, in the list's own coordinates.
    fn in_list(&self, x: f32, y: f32) -> (f32, f32) {
        let (left, top, ..) = self.items_area.get();
        (x - left - PAD, y - top - PAD + self.scrolled())
    }

    /// The rows touching the box from `a` to `b`, in the list's coordinates.
    fn rows_in(&self, a: (f32, f32), b: (f32, f32)) -> Vec<u32> {
        let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
        let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
        let count = self.rows.len();
        if count == 0 {
            return Vec::new();
        }
        if self.view.is_details() {
            let (height, ..) = row_size(self.view);
            let first = (y0 / height).floor().max(0.) as usize;
            let last = ((y1 / height).floor().max(0.) as usize).min(count - 1);
            return (first..=last).filter(|&row| row < count).map(|row| self.rows[row]).collect();
        }
        let line = cell(self.view).height + 4.;
        let width = self.cell_width;
        let per_line = self.per_line.max(1);
        let first_line = (y0 / line).floor().max(0.) as usize;
        let last_line = (y1 / line).floor().max(0.) as usize;
        let first_column = (x0 / width).floor().max(0.) as usize;
        let last_column = ((x1 / width).floor().max(0.) as usize).min(per_line - 1);
        let mut found = Vec::new();
        for line in first_line..=last_line {
            for column in first_column..=last_column {
                let row = line * per_line + column;
                if row < count {
                    found.push(self.rows[row]);
                }
            }
        }
        found
    }

    /// Whether an item is under a point of the window.
    fn item_under(&self, x: f32, y: f32) -> bool {
        let at = self.in_list(x, y);
        !self.rows_in(at, at).is_empty()
    }

    /// A press on the list: on empty space, a box starts.
    pub(super) fn band_down(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
        if self.item_under(x, y) || self.showing_results() {
            return;
        }
        let start = self.in_list(x, y);
        self.band = Some(Band {
            start,
            now: start,
            base: if event.modifiers.control { self.selected.clone() } else { BTreeSet::new() },
            moved: false,
        });
        cx.notify();
    }

    /// The pointer moved while a box is out: what it touches is selected.
    pub(super) fn band_move(&mut self, x: f32, y: f32, cx: &mut Context<Self>) {
        let now = self.in_list(x, y);
        let Some(band) = &mut self.band else { return };
        band.now = now;
        if !band.moved && (now.0 - band.start.0).hypot(now.1 - band.start.1) < 4. {
            return;
        }
        band.moved = true;
        let (start, base) = (band.start, band.base.clone());
        let mut selected = base;
        selected.extend(self.rows_in(start, now));
        self.cursor = selected.iter().next_back().copied();
        self.anchor = self.cursor;
        self.selected = selected;
        cx.notify();
    }

    /// The box, drawn over the list, while it's out.
    pub(super) fn band_view(&self, cx: &Context<Self>) -> Option<impl IntoElement + use<>> {
        let band = self.band.as_ref().filter(|band| band.moved)?;
        let theme = cx.theme();
        let scrolled = self.scrolled();
        let (x0, x1) = (band.start.0.min(band.now.0), band.start.0.max(band.now.0));
        let (y0, y1) = (band.start.1.min(band.now.1), band.start.1.max(band.now.1));
        let mut fill = theme.accent;
        fill.alpha = 0.15;
        Some(
            div()
                .absolute()
                .left(px(x0 + PAD))
                .top(px(y0 + PAD - scrolled))
                .w(px(x1 - x0))
                .h(px(y1 - y0))
                .rounded(px(3.))
                .bg(fill)
                .border_1()
                .border_color(theme.accent),
        )
    }
}

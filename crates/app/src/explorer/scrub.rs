//! Scrubbing over a video's thumbnail in the grid: moving the pointer across it shows pictures
//! from through the video, as on a video site, and leaving shows the thumbnail again.

use super::*;
use waykit::{Div, Stateful};

/// How many pictures a video is scrubbed through.
const FRAMES: usize = 8;

impl Explorer {
    /// Makes a video's item in the grid scrub under the pointer.
    pub(super) fn scrubbing(&self, element: Stateful<Div>, at: u32, cx: &Context<Self>) -> Stateful<Div> {
        let bounds = self.scrub_bounds.clone();
        element
            .relative()
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                this.scrub_move(at, f32::from(event.position.x), cx)
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if !*hovered && this.scrub.is_some_and(|(on, _)| on == at) {
                    this.scrub = None;
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |area, (), _, _| {
                        bounds
                            .borrow_mut()
                            .insert(at, (f32::from(area.origin.x), f32::from(area.size.width)));
                    },
                )
                .absolute()
                .inset_0(),
            )
    }

    /// The pointer moved over video `at`: the picture for where it is across, its pictures made
    /// first, off the window's thread, if they aren't yet.
    fn scrub_move(&mut self, at: u32, x: f32, cx: &mut Context<Self>) {
        let Some((left, width)) = self.scrub_bounds.borrow().get(&at).copied() else { return };
        let Some(entry) = self.entries.get(at as usize) else { return };
        let path = self.path.join(&entry.name);
        let count = match self.scrub_frames.get(&path) {
            Some(frames) if frames.is_empty() => return,
            Some(frames) => frames.len(),
            None => {
                // Being made: empty until they're in.
                self.scrub_frames.insert(path.clone(), Vec::new());
                cx.spawn(async move |this, cx| {
                    let making = path.clone();
                    let frames = cx
                        .background_executor()
                        .spawn(async move { wayplorer_thumbs::video_frames(&making, FRAMES, 256) })
                        .await;
                    this.update(cx, |this, cx| {
                        this.scrub_frames.insert(path, frames);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                return;
            }
        };
        let across = ((x - left) / width.max(1.)).clamp(0., 0.999);
        let frame = ((across * count as f32) as usize).min(count - 1);
        if self.scrub != Some((at, frame)) {
            self.scrub = Some((at, frame));
            cx.notify();
        }
    }
}

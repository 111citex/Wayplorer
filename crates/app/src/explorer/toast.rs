//! Messages, as a toast floating over the bottom of the files: a spinner while something runs,
//! an orange mark when something went wrong, a check when something's done. Finished ones go
//! away by themselves.

use super::*;

/// What a message is about, from how it reads.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Running,
    Problem,
    Info,
    Done,
}

fn kind_of(text: &str) -> Kind {
    if text.ends_with('…') {
        Kind::Running
    } else if ["Couldn't", "Can't", "Give "].iter().any(|start| text.starts_with(start)) {
        Kind::Problem
    } else if text.starts_with("Nothing") {
        Kind::Info
    } else {
        Kind::Done
    }
}

/// Apple's orange, for the dark appearance.
const ORANGE: u32 = 0xFF9F0A;

impl Explorer {
    /// Starts the clock on a message that just appeared, so it goes away by itself: called while
    /// drawing. A running one stays until whatever runs replaces it.
    pub(super) fn time_message(&mut self, cx: &mut Context<Self>) {
        if self.message == self.message_seen {
            return;
        }
        self.message_seen = self.message.clone();
        let Some(text) = self.message.clone() else { return };
        let wait = match kind_of(&text) {
            Kind::Running => return,
            Kind::Problem => Duration::from_secs(6),
            Kind::Info | Kind::Done => Duration::from_secs(4),
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                if this.message.as_ref() == Some(&text) {
                    this.message = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// The message, if there is one, floating centered over the bottom of the window.
    pub(super) fn toast(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let text = self.message.clone()?;
        let theme = cx.theme();
        let kind = kind_of(&text);
        let mark = match kind {
            Kind::Running => Spinner::new("toast-spinner").size(ButtonSize::Mini).into_any_element(),
            Kind::Problem | Kind::Info | Kind::Done => svg()
                .data(match kind {
                    Kind::Problem => icons::NOTE_PROBLEM,
                    Kind::Info => icons::NOTE_INFO,
                    _ => icons::NOTE_DONE,
                })
                .size(px(16.))
                .flex_none()
                .text_color(match kind {
                    Kind::Problem => theme.readable(waykit::rgb(ORANGE)),
                    Kind::Info => theme.secondary_label,
                    _ => theme.readable(theme.accent),
                })
                .into_any_element(),
        };
        let (hover, secondary) = (theme.control_hover, theme.secondary_label);
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                // Above the status bar.
                .bottom(px(40.))
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("toast")
                        .occlude()
                        .flex()
                        .items_center()
                        .gap_2()
                        .max_w(px(520.))
                        .min_h(px(36.))
                        .pl_3()
                        .pr_1p5()
                        .py_1p5()
                        .rounded(px(12.))
                        .rounded_smoothing(1.)
                        .bg(theme.glass)
                        .backdrop_blur(px(30.))
                        .border_1()
                        .border_color(theme.separator)
                        .shadow_lg()
                        .text_size(px(13.))
                        .text_color(theme.label)
                        .child(mark)
                        .child(div().min_w_0().flex_shrink(1.).child(text))
                        .child(
                            div()
                                .id("toast-close")
                                .flex_none()
                                .p_1()
                                .rounded_full()
                                .cursor_pointer()
                                .bg(clear(hover))
                                .hover_style(move |style| style.bg(hover))
                                .transitions(|transitions| transitions.bg(HOVER.with_easing(ease_in_out)))
                                .child(svg().data(icons::CLOSE).size(px(10.)).text_color(secondary))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.message = None;
                                    cx.notify();
                                })),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_read_as_their_kind() {
        assert!(kind_of("Extracting notes.zip…") == Kind::Running);
        assert!(kind_of("Couldn't open it: no app") == Kind::Problem);
        assert!(kind_of("Can't find \"/x\"") == Kind::Problem);
        assert!(kind_of("Nothing to undo") == Kind::Info);
        assert!(kind_of("Wayplorer opens folders now") == Kind::Done);
    }
}

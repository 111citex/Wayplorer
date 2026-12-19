//! Tabs: several folders in one window, each with its own back and forward. The bar shows
//! once there are two.

use super::*;

impl Explorer {
    /// Opens `path` in a new tab, after the current one; `switch` goes to it, else it opens
    /// behind (as a middle click does).
    pub(super) fn new_tab(
        &mut self,
        path: PathBuf,
        switch: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.active_tab + 1;
        self.tabs.insert(at, (path.clone(), History::default()));
        if switch {
            self.switch_tab(at, window, cx);
        } else {
            cx.notify();
        }
    }

    /// Shows tab `to`, keeping the current one's folder and history.
    pub(super) fn switch_tab(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        if to >= self.tabs.len() || to == self.active_tab {
            return;
        }
        let history = std::mem::take(&mut self.history);
        self.tabs[self.active_tab] = (self.path.clone(), history);
        let (path, history) = std::mem::take(&mut self.tabs[to]);
        self.active_tab = to;
        self.history = history;
        self.load(path, window, cx);
    }

    /// Closes tab `at`. The last tab stays.
    pub(super) fn close_tab(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() <= 1 || at >= self.tabs.len() {
            return;
        }
        if at == self.active_tab {
            self.tabs.remove(at);
            let to = at.min(self.tabs.len() - 1);
            let (path, history) = std::mem::take(&mut self.tabs[to]);
            self.active_tab = to;
            self.history = history;
            self.load(path, window, cx);
        } else {
            self.tabs.remove(at);
            if at < self.active_tab {
                self.active_tab -= 1;
            }
            cx.notify();
        }
    }

    /// The tab bar, when there's more than one tab.
    pub(super) fn tab_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if self.tabs.len() < 2 {
            return None;
        }
        let theme = cx.theme();
        let (active, hover, secondary) =
            (theme.control_active, theme.control_hover, theme.secondary_label);
        Some(
            div()
                .flex()
                .items_center()
                .gap_1()
                .px_2()
                .pb_1p5()
                .children(self.tabs.iter().enumerate().map(|(at, (path, _))| {
                    let current = at == self.active_tab;
                    let shown = if current { &self.path } else { path };
                    div()
                        .id(("tab", at))
                        .map(|element| self.drop_target(element, shown.clone(), false, true, cx))
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .max_w(px(220.))
                        .items_center()
                        .gap_1()
                        .h(px(28.))
                        .pl_3()
                        .pr_1()
                        .rounded(px(8.))
                        .rounded_smoothing(1.)
                        .bg(if current { active } else { clear(hover) })
                        .when(!current, |this| {
                            this.hover_style(move |style| style.bg(hover)).transitions(
                                |transitions| transitions.bg(HOVER.with_easing(ease_in_out)),
                            )
                        })
                        .text_size(px(12.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .when(!current, |this| this.text_color(secondary))
                                .child(display_name(shown).into_owned()),
                        )
                        .child(
                            div()
                                .id(("close-tab", at))
                                .flex_none()
                                .rounded_full()
                                .p_1()
                                .hover_style(move |style| style.bg(hover))
                                .child(svg().data(icons::CLOSE).size(px(9.)).text_color(secondary))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_tab(at, window, cx);
                                })),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.switch_tab(at, window, cx)
                        }))
                        .on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(move |this, _, window, cx| this.close_tab(at, window, cx)),
                        )
                }))
                .child(
                    Button::icon_only("new-tab", icons::PLUS, "New tab")
                        .style(ButtonStyle::Plain)
                        .size(ButtonSize::Mini)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let path = this.path.clone();
                            this.new_tab(path, true, window, cx)
                        })),
                ),
        )
    }
}

impl Explorer {
    /// Shows `folder` in a new tab (or here, if it's the folder shown), with `item` selected:
    /// what "Show in folder" from another app does to an open window.
    pub fn show_in_tab(
        &mut self,
        folder: PathBuf,
        item: Option<std::ffi::OsString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.path != folder {
            self.new_tab(folder, true, window, cx);
            if let Some(item) = item {
                self.keep_selected = vec![item.clone()];
                self.reselect = Some(item);
            }
        } else if let Some(item) = item {
            // Already listed here: selected at once.
            if let Some(at) = self.entries.iter().position(|entry| entry.name == item) {
                self.selected = BTreeSet::from([at as u32]);
                self.cursor = Some(at as u32);
                self.anchor = self.cursor;
                self.reselect = Some(item);
            }
        }
        cx.notify();
    }
}

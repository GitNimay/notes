//! Settings page: font dropdown, size, themes, colors, toggles.

use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Stateful, StatefulInteractiveElement, Styled, Window, anchored, deferred, div,
    point, prelude::*, px, rgb, svg,
};

use super::{FALLBACK_FONT, NotesApp, SIZES, TITLEBAR_H, ease_out};
use crate::theme;
use crate::update::Status;

/// A click that closed the menu via "click outside" and a button press that toggles it arrive
/// together; this window tells them apart.
const SAME_CLICK: Duration = Duration::from_millis(80);

impl NotesApp {
    fn toggle_font_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu_closed.elapsed() > SAME_CLICK {
            self.font_menu = !self.font_menu;
            self.menu_gen += 1;
            cx.notify();
        }
    }

    fn close_font_menu(&mut self, cx: &mut Context<Self>) {
        self.font_menu = false;
        self.menu_closed = Instant::now();
        cx.notify();
    }

    fn font_menu(&self, max_h: gpui::Pixels, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let current = self.data.appearance.font.as_str();
        let items = self.fonts.iter().enumerate().map(|(i, &name)| {
            div()
                .id(("font", i))
                .h(px(32.))
                .px(px(12.))
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .font_family(name)
                .text_size(px(15.))
                .text_color(rgb(t.ink))
                .hover(move |d| d.bg(rgb(t.faint)))
                .child(name)
                .when(name == current, |d| {
                    d.child(
                        svg()
                            .path("icons/check.svg")
                            .size(px(14.))
                            .text_color(self.ink()),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_appearance(cx, |s| s.font = name.into());
                    this.close_font_menu(cx);
                }))
        });
        div()
            .id("font-menu")
            // Keep clicks from reaching the controls underneath.
            .occlude()
            .w(px(232.))
            .max_h(max_h)
            .py(px(4.))
            .overflow_y_scroll()
            .rounded(px(8.))
            .bg(rgb(t.tint))
            .border_1()
            .border_color(rgb(t.border))
            .shadow_md()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_font_menu(cx)))
            .children(items)
            .with_animation(
                ("font-menu", self.menu_gen),
                Animation::new(Duration::from_millis(120)).with_easing(ease_out),
                |el, t| el.opacity(t).relative().top(px(4. * (1. - t))),
            )
    }

    pub(super) fn settings_pane(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let s = &self.data.appearance;
        // Copy out only what this page shows; cloning `Status` would deep-copy the release notes.
        let (auto_list, always_on_top, status_ready, status_label) = {
            let hub = self.hub.read(cx);
            (
                hub.store.settings.auto_list,
                hub.store.settings.always_on_top,
                matches!(&hub.update, Status::Ready(_)),
                hub.update.label(),
            )
        };
        let t = self.theme();
        let ink = self.ink();
        let dim = rgb(t.dim);
        let label = |text: &'static str| div().text_size(px(12.)).text_color(dim).child(text);
        let section = |text: &'static str| div().flex().flex_col().gap(px(8.)).child(label(text));
        let row = || div().flex().items_center().justify_between().min_h(px(28.));
        let toggle = |id: &'static str, on: bool| {
            div()
                .id(id)
                .w(px(38.))
                .h(px(22.))
                .px(px(3.))
                .flex()
                .items_center()
                .rounded_full()
                .cursor_pointer()
                .bg(if on { ink } else { rgb(t.faint).into() })
                .when(on, |d| d.justify_end())
                .child(div().size(px(16.)).rounded_full().bg(rgb(t.bg)))
        };
        // Colored dot; the check uses `check` so it stays visible on any fill.
        let swatch = |id: (&'static str, usize), fill: u32, check: u32, selected: bool| {
            div()
                .id(id)
                .size(px(26.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(rgb(fill))
                .border_1()
                .border_color(rgb(t.faint))
                .when(selected, |d| {
                    d.child(
                        svg()
                            .path("icons/check.svg")
                            .size(px(14.))
                            .text_color(rgb(check)),
                    )
                })
        };
        let swatch_row = || div().flex().flex_wrap().gap(px(8.));

        let max_h = (window.bounds().size.height - px(TITLEBAR_H + 110.)).max(px(120.));
        let font_button = div()
            .relative()
            .w_full()
            .child(
                div()
                    .id("font-button")
                    .h(px(36.))
                    .w_full()
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(t.border))
                    .cursor_pointer()
                    .hover(move |d| d.bg(rgb(t.tint)))
                    .font_family(self.font_shared.clone())
                    .text_size(px(15.))
                    .text_color(rgb(t.ink))
                    .child(self.font_shared.clone())
                    .child(
                        svg()
                            .path("icons/chevron.svg")
                            .size(px(16.))
                            .text_color(dim),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.toggle_font_menu(cx)),
                    ),
            )
            .when(self.font_menu, |d| {
                d.child(
                    deferred(
                        anchored()
                            .snap_to_window_with_margin(px(8.))
                            .offset(point(px(0.), px(4.)))
                            .child(self.font_menu(max_h, cx)),
                    )
                    .with_priority(1),
                )
            });

        let themes = swatch_row().children((0..theme::THEME_COUNT).map(|i| {
            let th = theme::theme(i);
            swatch(("theme", i), th.bg, th.ink, i == s.theme).on_click(
                cx.listener(move |this, _, _, cx| this.change_appearance(cx, |s| s.theme = i)),
            )
        }));
        let colors = swatch_row().children((0..theme::TEXT_COLOR_COUNT).map(|i| {
            swatch(("color", i), theme::text_color(&t, i), t.bg, i == s.color).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.change_appearance(cx, |s| s.color = i);
                }),
            )
        }));

        let step_button =
            |id: &'static str, icon: &'static str| Self::icon_button(id, icon, ink, t.tint);
        div()
            .id("settings")
            .track_focus(&self.focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .font_family(FALLBACK_FONT)
            .text_size(px(13.))
            .text_color(rgb(t.ink))
            .child(section("Font").child(font_button))
            .child(
                row().child(label("Font size")).child(
                    div()
                        .flex()
                        .items_center()
                        .child(
                            step_button("smaller", "icons/minus.svg").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.change_appearance(cx, |s| {
                                        s.font_size = (s.font_size - 1).max(*SIZES.start());
                                    });
                                },
                            )),
                        )
                        .child(
                            div()
                                .w(px(32.))
                                .flex()
                                .justify_center()
                                .font_weight(FontWeight::MEDIUM)
                                .child(s.font_size.to_string()),
                        )
                        .child(
                            step_button("larger", "icons/plus.svg").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.change_appearance(cx, |s| {
                                        s.font_size = (s.font_size + 1).min(*SIZES.end());
                                    });
                                },
                            )),
                        ),
                ),
            )
            .child(section("Note color").child(themes))
            .child(section("Text color").child(colors))
            .child(row().child(label("Auto-continue lists")).child(
                toggle("auto-list", auto_list).on_click(cx.listener(|this, _, _, cx| {
                    this.change_global(cx, |s| s.auto_list = !s.auto_list);
                })),
            ))
            .child(row().child(label("Always on top")).child(
                toggle("topmost", always_on_top).on_click(cx.listener(|this, _, _, cx| {
                    this.change_global(cx, |s| s.always_on_top = !s.always_on_top);
                })),
            ))
            .child(
                row()
                    .child(label(concat!("Notes v", env!("CARGO_PKG_VERSION"))))
                    .child(div().text_color(dim).child(status_label))
                    .child(
                        div()
                            .id("check-update")
                            .px(px(14.))
                            .h(px(30.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(rgb(t.border))
                            .cursor_pointer()
                            .hover(move |d| d.bg(rgb(t.tint)))
                            .child(if status_ready {
                                "Restart to update"
                            } else {
                                "Check for updates"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                if matches!(this.hub.read(cx).update, Status::Ready(_)) {
                                    this.restart_to_update(cx);
                                } else {
                                    this.hub.update(cx, |h, cx| h.check_updates(cx));
                                }
                            })),
                    ),
            )
            .child(
                row().child(
                    div()
                        .id("quit")
                        .px(px(14.))
                        .h(px(30.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(rgb(t.border))
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(t.tint)))
                        .child("Quit")
                        .on_click(cx.listener(|this, _, _, cx| this.quit(cx))),
                ),
            )
    }
}

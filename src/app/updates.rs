//! Update checks (startup + every 6 h), the "Update ready" card and the restart hand-off.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, Context, FontWeight, InteractiveElement, IntoElement,
    ParentElement, StatefulInteractiveElement, Styled, div, prelude::*, px, rgb,
};

use super::{NotesApp, ease_out};
use crate::hub::Hub;
use crate::update::{self, Status};
use crate::win;

const FIRST_CHECK: Duration = Duration::from_secs(5);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// Height of the delete toast, so the card can sit above it.
const TOAST_CLEARANCE: f32 = 44.;

impl Hub {
    /// Background loop; does nothing in debug builds unless `NOTES_UPDATE_TEST=1`.
    pub fn start_update_loop(&mut self, cx: &mut Context<Self>) {
        if !update::enabled() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FIRST_CHECK).await;
            loop {
                if this.update(cx, |this, cx| this.check_updates(cx)).is_err() {
                    return;
                }
                cx.background_executor().timer(CHECK_EVERY).await;
            }
        })
        .detach();
    }

    pub fn check_updates(&mut self, cx: &mut Context<Self>) {
        if matches!(self.update, Status::Checking | Status::Ready(_)) {
            return;
        }
        self.update = Status::Checking;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { update::check() })
                .await;
            this.update(cx, |this, cx| {
                this.update = match result {
                    Ok(Some(u)) => Status::Ready(u),
                    Ok(None) => Status::UpToDate,
                    Err(e) => {
                        eprintln!("notes: update check failed: {e}");
                        Status::Failed
                    }
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }
}

impl NotesApp {
    pub(super) fn restart_to_update(&mut self, cx: &mut Context<Self>) {
        let Status::Ready(u) = self.hub.read(cx).update.clone() else {
            return;
        };
        self.flush(cx);
        win::release_single_instance();
        match update::launch(&u) {
            Ok(()) => cx.quit(),
            Err(e) => {
                eprintln!("notes: could not start installer: {e}");
                win::claim_single_instance();
                self.hub.update(cx, |h, cx| {
                    h.update = Status::Failed;
                    cx.notify();
                });
            }
        }
    }

    pub(super) fn update_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // One card is enough: only the first window shows it. Check that (and readiness) before
        // borrowing the texts, so other windows and a dismissed card copy nothing.
        let (version, notes) = {
            let hub = self.hub.read(cx);
            if hub.update_later || !hub.is_first(self.data.id) {
                return None;
            }
            let Status::Ready(u) = &hub.update else {
                return None;
            };
            (u.version.clone(), u.notes.clone())
        };
        let t = self.theme();
        let button = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .px(px(12.))
                .h(px(28.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .child(text)
        };
        let card = div()
            .id("update-card")
            .occlude()
            .w_full()
            .max_w(px(340.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .rounded(px(8.))
            .bg(rgb(t.tint))
            .border_1()
            .border_color(rgb(t.border))
            .shadow_md()
            .text_size(px(13.))
            .text_color(rgb(t.ink))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("Update ready \u{b7} v{}", version)),
            )
            .when(!notes.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(t.dim))
                                .child("What's new"),
                        )
                        .child(
                            div()
                                .id("update-notes")
                                .max_h(px(96.))
                                .overflow_y_scroll()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .child(notes),
                        ),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        button("update-later", "Later")
                            .text_color(rgb(t.dim))
                            .hover(move |d| d.bg(rgb(t.faint)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.hub.update(cx, |h, cx| {
                                    h.update_later = true;
                                    cx.notify();
                                });
                            })),
                    )
                    .child(
                        button("update-restart", "Restart to update")
                            .bg(self.ink())
                            .text_color(rgb(t.bg))
                            .font_weight(FontWeight::MEDIUM)
                            .on_click(cx.listener(|this, _, _, cx| this.restart_to_update(cx))),
                    ),
            )
            .with_animation(
                "update-card",
                Animation::new(Duration::from_millis(150)).with_easing(ease_out),
                |el, t| el.opacity(t).mb(px(-12. * (1. - t))),
            );
        let lift = if self.toast.is_some() {
            TOAST_CLEARANCE
        } else {
            0.
        };
        Some(
            div()
                .absolute()
                .bottom(px(14. + lift))
                .left(px(12.))
                .right(px(12.))
                .flex()
                .justify_center()
                .child(card)
                .into_any_element(),
        )
    }
}

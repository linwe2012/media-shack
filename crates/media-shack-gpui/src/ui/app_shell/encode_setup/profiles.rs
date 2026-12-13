use super::super::MediaShackApp;
use crate::models::QueueTab;
use crate::ui::components::*;
use crate::ui::palette::SaveNameKind;
use crate::ui::theme::Palette;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::sync::Arc;

impl MediaShackApp {
    fn apply_waiting_ids(
        &mut self,
        queue_id: String,
        ids: Arc<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        if self.transcode.applying_waiting || self.active_queue_id() != queue_id {
            return;
        }
        if ids.is_empty() {
            self.set_error("Select a waiting job or clear your selection.");
            cx.notify();
            return;
        }
        if !self.flush_active_tab_setup_sync(Some(&queue_id), cx) {
            return;
        }
        self.transcode.applying_waiting = true;
        self.set_status(format!("Applying settings to {} waiting job(s)…", ids.len()));
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let target = queue_id.clone();
            let result = cx.background_executor().spawn(async move {
                backend.apply_queue_settings_to_waiting(&target, Some(ids.as_slice()))
            }).await;
            let _ = this.update(cx, |app, cx| {
                app.transcode.applying_waiting = false;
                match result {
                    Ok(n) => app.set_status(format!("Applied queue settings to {n} waiting job(s).")),
                    Err(e) => app.set_error(e),
                }
                app.reload_meta_only(cx);
                app.ensure_tab_rows_loaded(&queue_id, true, cx);
                app.ensure_queue_jobs_loaded(&queue_id, true, cx);
                if app.active_queue_id() == queue_id {
                    if let Some(id) = app.transcode.detail_job_id.clone() {
                        app.reload_detail_job(&id, cx);
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn render_encode_setup_profile_card(
        &self,
        tab: &QueueTab,
        cx: &mut Context<Self>,
    ) -> Div {
        let profiles = self
            .meta
            .as_ref()
            .map(|m| m.profiles.clone())
            .unwrap_or_default();
        // The label and the click share the same immutable set. Never expand
        // a selection containing only completed/active jobs to the whole queue.
        let checked = &self.transcode.queue_checked_ids;
        let waiting = &self.filter.cached_waiting_ids;
        let targets = if checked.is_empty() {
            waiting.clone()
        } else {
            Arc::new(waiting.iter().filter(|id| checked.contains(*id)).cloned().collect())
        };
        let apply_label = if self.transcode.applying_waiting {
            "Applying…".to_string()
        } else if checked.is_empty() {
            format!("Apply to Waiting ({})", targets.len())
        } else if targets.is_empty() {
            "No editable selection".to_string()
        } else {
            format!("Apply to Selected ({})", targets.len())
        };
        let can_apply = !self.transcode.applying_waiting && !targets.is_empty();
        let apply_help = if !self.transcode.queue_view_active || waiting.is_empty() {
            "Used automatically when adding to Queue."
        } else if targets.is_empty() {
            "Select a waiting job or clear the selection to apply to all waiting jobs."
        } else if checked.is_empty() {
            "Use Apply to update existing waiting jobs."
        } else {
            "Apply updates only selected waiting jobs."
        };
        let qid_apply_waiting = tab.id.clone();
        let qid_cycle_profile = tab.id.clone();
        let current_pid = tab.profile_id.clone();
        let profiles_cycle = profiles.clone();

        div()
            .flex()
            .flex_col()
            .min_w_0()
            .overflow_hidden()
            .gap(px(7.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(Palette::surface())
            .border_1()
            .border_color(Palette::border())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .min_w_0()
                    .gap(px(6.0))
                    .text_xs()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Palette::text())
                            .whitespace_nowrap()
                            .child("Workflow Profile"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .min_w_0()
                            .gap(px(4.0))
                            .when(self.transcode.queue_view_active && !waiting.is_empty(), |row| {
                                row.child(
                                    div()
                                        .id("btn-apply-waiting")
                                        .px(px(8.0))
                                        .py(px(2.0))
                                        .rounded_full()
                                        .when(!can_apply, |btn| btn.opacity(0.55))
                                        .whitespace_nowrap()
                                        .bg(Palette::accent_soft())
                                        .border_1()
                                        .border_color(Palette::accent_border())
                                        .text_color(Palette::accent_text())
                                        .font_weight(FontWeight::MEDIUM)
                                        .when(can_apply, |btn| {
                                            btn.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                                this.apply_waiting_ids(
                                                    qid_apply_waiting.clone(), targets.clone(), cx,
                                                );
                                            }))
                                        })
                                        .child(apply_label),
                                )
                            })
                            .child(
                                div()
                                    .id("btn-save-profile")
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .cursor_pointer()
                                    .whitespace_nowrap()
                                    .bg(Palette::surface())
                                    .border_1()
                                    .border_color(Palette::border())
                                    .text_color(Palette::accent_text())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_save_name_modal(SaveNameKind::Profile, window, cx);
                                    }))
                                    .child("+ Save Profile"),
                            )
                            .when_some(tab.profile_id.clone(), |d, pid_del| {
                                d.child(
                                    div()
                                        .id("btn-del-profile")
                                        .p(px(3.0))
                                        .rounded(px(5.0))
                                        .cursor_pointer()
                                        .bg(Palette::surface())
                                        .border_1()
                                        .border_color(Palette::border())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Err(err) = this.backend.delete_profile(&pid_del) {
                                                this.set_error(err);
                                                cx.notify();
                                            } else {
                                                this.set_status("Deleted workflow profile.");
                                                this.reload_meta_only(cx);
                                            }
                                        }))
                                        .child(lucide_icon(IconName::Trash, 11.0, Palette::danger())),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .id("sel-workflow-profile")
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .bg(Palette::canvas())
                    .border_1()
                    .border_color(Palette::border())
                    .hover(|s| s.border_color(Palette::accent_border()))
                    .text_xs()
                    .text_color(Palette::text())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if profiles_cycle.is_empty() {
                            this.set_status(
                                "No saved Workflow Profiles yet — using Custom / Queue Settings.",
                            );
                            cx.notify();
                            return;
                        }
                        let next_pid: Option<&str> = match current_pid.as_deref() {
                            None => profiles_cycle.first().map(|p| p.id.as_str()),
                            Some(cur) => {
                                let idx = profiles_cycle.iter().position(|p| p.id == cur);
                                idx.and_then(|i| profiles_cycle.get(i + 1))
                                    .map(|p| p.id.as_str())
                            }
                        };
                        match this
                            .backend
                            .apply_profile_to_queue(&qid_cycle_profile, next_pid)
                        {
                            Ok(_) => {
                                this.invalidate_pending_tab_update(Some(&qid_cycle_profile));
                                this.reload_meta_only(cx);
                                this.sync_active_tab_setup_controls(window, cx);
                            }
                            Err(e) => {
                                this.set_error(e);
                                cx.notify();
                            }
                        }
                    }))
                    .child(
                        tab.profile_name
                            .clone()
                            .unwrap_or_else(|| "Custom / Queue Settings".to_string()),
                    )
                    .child(lucide_icon(IconName::ChevronDown, 12.5, Palette::muted())),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(Palette::muted())
                    .child(apply_help),
            )
    }
}

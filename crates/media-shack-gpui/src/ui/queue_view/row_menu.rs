use super::helpers::{
    collect_saved_preset_retry_options, is_noticeably_larger_job, is_publish_recoverable,
};
use crate::models::{CleanupOutcome, JobRecord, JobStatus, OutputMode};
use crate::ui::app_shell::MediaShackApp;
use crate::ui::theme::Palette;
use gpui_kit::*;

pub(in crate::ui) fn job_has_deletable_output(job: &JobRecord) -> bool {
    let has_completed_output = job.status == JobStatus::Completed
        && job.cleanup_outcome != CleanupOutcome::Trashed
        && !job.destination_path.is_empty()
        && job.destination_path != job.source_path;
    let has_staged = job
        .staged_path
        .as_deref()
        .is_some_and(|p| !p.trim().is_empty());
    has_completed_output || has_staged
}

#[derive(Debug, Clone)]
pub(in crate::ui) enum QueueRowMenuEntry {
    Separator,
    Action {
        id: String,
        label: String,
        danger: bool,
        disabled: bool,
        disabled_reason: Option<String>,
    },
}

impl QueueRowMenuEntry {
    fn action(id: impl Into<String>, label: impl Into<String>, danger: bool) -> Self {
        Self::Action {
            id: id.into(),
            label: label.into(),
            danger,
            disabled: false,
            disabled_reason: None,
        }
    }

    fn action_disabled(
        id: impl Into<String>,
        label: impl Into<String>,
        danger: bool,
        disabled: bool,
        disabled_reason: Option<String>,
    ) -> Self {
        Self::Action {
            id: id.into(),
            label: label.into(),
            danger,
            disabled,
            disabled_reason,
        }
    }
}

impl MediaShackApp {
    /// Returns the first completed job (and its 1-based queue rank) that already replaced `source_path`.
    pub(in crate::ui) fn find_replaced_sibling_for_job(&self, job: &JobRecord) -> Option<(String, usize)> {
        let src = job.source_path.trim();
        if src.is_empty() {
            return None;
        }
        let qid = self.active_queue_id();
        let jobs = self.queue_ui.queued_jobs_cache.get(&qid)?;
        for (idx, candidate) in jobs.iter().enumerate() {
            if candidate.source_path.trim() == src
                && candidate.status == JobStatus::Completed
                && (candidate.cleanup_outcome == CleanupOutcome::Trashed
                    || candidate.output_mode == OutputMode::ReplaceOriginal
                    || candidate.destination_path == candidate.source_path)
            {
                return Some((candidate.id.clone(), idx + 1));
            }
        }
        None
    }

    /// Single shared action builder for both the queue row `⋯` dropdown (flat and grouped views)
    /// and the single-row right-click context menu.
    pub(in crate::ui) fn build_queue_row_menu_entries(
        &self,
        job: &JobRecord,
        replaced_sibling: Option<&(String, usize)>,
    ) -> Vec<QueueRowMenuEntry> {
        let is_mock = job.source_path.starts_with("mock://");
        let is_busy = matches!(
            job.status,
            JobStatus::Probing | JobStatus::Encoding | JobStatus::Verifying | JobStatus::Publishing
        );
        let is_waiting = matches!(job.status, JobStatus::Ready | JobStatus::Queued);
        let is_stoppable = is_busy || is_waiting;
        let recoverable = is_publish_recoverable(job);
        let has_staged_partial = job
            .staged_path
            .as_deref()
            .is_some_and(|p| !p.trim().is_empty());
        let has_deletable_output = job_has_deletable_output(job);
        let is_suspended = job.status == JobStatus::Encoding
            && self
                .meta
                .as_ref()
                .is_some_and(|m| m.suspended_job_ids.iter().any(|id| id == &job.id));
        let row_prog = self
            .transcode
            .active_progresses
            .get(&job.id)
            .or_else(|| {
                self.transcode
                    .active_progress
                    .as_ref()
                    .filter(|p| p.job_id == job.id)
            });

        let can_open_delta = !is_mock
            && (job.status == JobStatus::Encoding
                || (job.status == JobStatus::Completed
                    && job.cleanup_outcome != CleanupOutcome::Trashed
                    && !job.destination_path.is_empty()
                    && job.destination_path != job.source_path)
                || has_staged_partial);
        let can_replace_orig = job.status == JobStatus::Completed
            && job.cleanup_outcome != CleanupOutcome::Trashed
            && !job.destination_path.is_empty()
            && job.destination_path != job.source_path;
        let is_self_replaced = job.cleanup_outcome == CleanupOutcome::Trashed
            || job.output_mode == OutputMode::ReplaceOriginal
            || (!job.destination_path.is_empty() && job.destination_path == job.source_path);
        let is_source_replaced = is_self_replaced || replaced_sibling.is_some();

        let src_exists = !is_mock && std::path::Path::new(&job.source_path).is_file();
        let output_only = !is_mock
            && !src_exists
            && job.status == JobStatus::Completed
            && !job.destination_path.trim().is_empty()
            && std::path::Path::new(&job.destination_path).is_file();
        let can_retry_preset = !is_mock && (src_exists || output_only);
        let saved_presets = if can_retry_preset {
            collect_saved_preset_retry_options(self.meta.as_ref(), &job.recipe)
        } else {
            Vec::new()
        };
        let noticeably_larger = can_retry_preset && is_noticeably_larger_job(job, row_prog);

        let mut entries: Vec<QueueRowMenuEntry> = Vec::new();

        // Primary inspection & control actions
        entries.push(QueueRowMenuEntry::action("inspect", "Inspect Details", false));

        if can_open_delta {
            let delta_label = if job.status == JobStatus::Completed {
                "Delta (Compare Output)"
            } else if recoverable {
                "Compare Staged"
            } else {
                "Delta (Live Preview)"
            };
            entries.push(QueueRowMenuEntry::action("compare", delta_label, false));
        }

        if job.status == JobStatus::Encoding {
            entries.push(QueueRowMenuEntry::action(
                if is_suspended {
                    "resume-encode"
                } else {
                    "suspend-encode"
                },
                if is_suspended {
                    "Resume Encode"
                } else {
                    "Pause Encode"
                },
                false,
            ));
        }

        if is_stoppable {
            entries.push(QueueRowMenuEntry::action("stop", "Stop Job", false));
        }

        if job.status == JobStatus::Completed && can_replace_orig {
            let lbl = if replaced_sibling.is_some() {
                "Replace original with this output…"
            } else {
                "Replace Original…"
            };
            entries.push(QueueRowMenuEntry::action("replace-orig", lbl, false));
        } else if job.status != JobStatus::Completed {
            if recoverable {
                entries.push(QueueRowMenuEntry::action(
                    "resolve",
                    "Resolve Staged Output…",
                    false,
                ));
            } else if matches!(
                job.status,
                JobStatus::Failed
                    | JobStatus::Interrupted
                    | JobStatus::Canceled
                    | JobStatus::NeedsAttention
                    | JobStatus::BelowSavingsTarget
            ) {
                entries.push(QueueRowMenuEntry::action("retry", "Retry Job", false));
                if job.status == JobStatus::Failed
                    && !job.recipe.tolerant_decode
                    && !has_staged_partial
                {
                    entries.push(QueueRowMenuEntry::action(
                        "retry-tolerant",
                        "Retry Tolerant (skip corrupt frames)",
                        false,
                    ));
                }
            }
        }

        if noticeably_larger {
            for pr in &saved_presets {
                entries.push(QueueRowMenuEntry::action(
                    format!("retry-preset:{}:{}", pr.kind, pr.id),
                    format!("Retry preset (Larger): {} ({})", pr.name, pr.summary),
                    false,
                ));
            }
        }

        if job.status != JobStatus::Listed {
            let requeue_label = if output_only {
                "Encode current output"
            } else {
                "Re-queue with current setup"
            };
            entries.push(QueueRowMenuEntry::action(
                "requeue",
                requeue_label,
                false,
            ));
        }

        if !noticeably_larger {
            for pr in &saved_presets {
                entries.push(QueueRowMenuEntry::action(
                    format!("retry-preset:{}:{}", pr.kind, pr.id),
                    format!("Retry preset: {} ({})", pr.name, pr.summary),
                    false,
                ));
            }
        }

        // File reveal & copy actions
        if !is_mock {
            entries.push(QueueRowMenuEntry::Separator);
            if !is_self_replaced && job.destination_path != job.source_path {
                entries.push(QueueRowMenuEntry::action(
                    "reveal-source",
                    "Reveal Original",
                    false,
                ));
            }
            if job.status == JobStatus::Completed && !job.destination_path.is_empty() {
                entries.push(QueueRowMenuEntry::action(
                    "reveal-output",
                    "Reveal Output",
                    false,
                ));
            } else if has_staged_partial {
                entries.push(QueueRowMenuEntry::action(
                    "reveal-staged",
                    "Reveal Staged Output",
                    false,
                ));
            }
            entries.push(QueueRowMenuEntry::action(
                "copy-filename",
                "Copy File Name",
                false,
            ));
            entries.push(QueueRowMenuEntry::action(
                "copy-source-path",
                "Copy Source Path",
                false,
            ));
            if !job.destination_path.is_empty() {
                entries.push(QueueRowMenuEntry::action(
                    "copy-output-path",
                    "Copy Output Path",
                    false,
                ));
            }
        }

        // Destructive & file-management actions
        let has_destructive_section =
            (!is_busy && has_deletable_output) || (!is_mock && !is_busy) || !is_busy;
        if has_destructive_section {
            entries.push(QueueRowMenuEntry::Separator);
        }

        if !is_busy && has_deletable_output {
            let is_partial = job.status != JobStatus::Completed;
            entries.push(QueueRowMenuEntry::action(
                "delete-output",
                if is_partial {
                    "Delete Partial Output…"
                } else {
                    "Delete Output…"
                },
                true,
            ));
            entries.push(QueueRowMenuEntry::action(
                "delete-output-perm-remove",
                if is_partial {
                    "Delete Partial Output Permanently & Remove…"
                } else {
                    "Delete Output Permanently & Remove…"
                },
                true,
            ));
        }

        if !is_mock && !is_busy {
            if !is_source_replaced {
                entries.push(QueueRowMenuEntry::action(
                    "rename-source",
                    "Rename Source Video…",
                    false,
                ));
            }
            let disabled_reason = if let Some((rid, rank)) = replaced_sibling {
                if rid != &job.id {
                    Some(format!("Already replaced by #{rank}"))
                } else {
                    Some("Already replaced".to_string())
                }
            } else if is_source_replaced {
                Some("Already replaced".to_string())
            } else {
                None
            };
            entries.push(QueueRowMenuEntry::action_disabled(
                "delete-source",
                "Delete Source Video…",
                true,
                is_source_replaced,
                disabled_reason,
            ));
        }

        if !is_busy {
            entries.push(QueueRowMenuEntry::action(
                "remove",
                "Remove from Queue",
                true,
            ));
        }

        entries
    }

    /// Shared renderer for `QueueRowMenuEntry` items inside a `⋯` dropdown surface.
    pub(in crate::ui) fn render_queue_row_menu_items(
        &self,
        id_prefix: &str,
        job: &JobRecord,
        entries: Vec<QueueRowMenuEntry>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        entries
            .into_iter()
            .enumerate()
            .map(|(idx, entry)| match entry {
                QueueRowMenuEntry::Separator => div()
                    .h(px(1.0))
                    .my(px(2.0))
                    .bg(Palette::border())
                    .into_any_element(),
                QueueRowMenuEntry::Action {
                    id,
                    label,
                    danger,
                    disabled,
                    disabled_reason,
                } => {
                    let mut el = div()
                        .id(SharedString::from(format!("{id_prefix}-{idx}-{id}")))
                        .flex()
                        .flex_col()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .text_xs()
                        .text_color(if disabled {
                            Palette::muted()
                        } else if danger {
                            Palette::danger()
                        } else {
                            Palette::text()
                        })
                        .child(label);
                    if let Some(reason) = disabled_reason.filter(|_| disabled) {
                        el = el.child(
                            div()
                                .text_size(px(10.0))
                                .text_color(Palette::muted())
                                .child(reason),
                        );
                    }
                    if disabled {
                        el.opacity(0.55).cursor_default().into_any_element()
                    } else {
                        let j_act = job.clone();
                        let act_id = id.clone();
                        el.cursor_pointer()
                            .hover(move |s| {
                                s.bg(if danger {
                                    Palette::danger_soft()
                                } else {
                                    Palette::hover_bg()
                                })
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.queue_ui.open_menu_job_id = None;
                                this.handle_queue_row_overflow_action(&j_act, &act_id, window, cx);
                            }))
                            .into_any_element()
                    }
                }
            })
            .collect()
    }
}

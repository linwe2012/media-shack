mod cleanup_replace;
mod command_palette;
mod job_batch_modals;
mod job_recipe_help;
pub(in crate::ui) use job_recipe_help::RECIPE_HELP_FOCUS_COUNT;
mod rename_delete;

pub use command_palette::{CommandPaletteView, PaletteAction};

use crate::queue_ops::StartQueueResponse;
use crate::ui::app_shell::MediaShackApp;
use gpui_kit::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveNameKind {
    Preset,
    Profile,
}

#[derive(Debug, Clone)]
pub struct PendingCleanupConsent {
    pub response: std::sync::Arc<StartQueueResponse>,
    /// When `Some(qid)`, single-tab enqueue for `job_ids`; when `None`, `start_all_ready_queues`.
    pub queue_id: Option<String>,
    pub job_ids: Vec<String>,
    pub start_now: bool,
}

#[derive(Debug, Clone)]
pub struct ReplaceLargerModalState {
    pub job_id: String,
    pub src_name: String,
    pub dest_name: String,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub permanent_delete: bool,
    pub trash_supported: bool,
    pub trash_note: Option<String>,
    pub backup_scope_key: Option<String>,
    pub backup_scope_request: Option<crate::models::ReplaceBackupRequest>,
    pub permanent_confirmation: Option<crate::models::ReplacePermanentConfirmation>,
    pub dont_ask_again: bool,
    /// `false` = this session, `true` = forever (persisted in Settings).
    pub scope_forever: bool,
    pub close_detail_on_confirm: bool,
    pub keep_backup: bool,
    pub review_token: Option<String>,
    pub review_reason: Option<String>,
    pub caps_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct DeleteSourceModalState {
    pub job_ids: Vec<String>,
    pub display_name: String,
    pub total_bytes: u64,
    pub busy: bool,
}

#[derive(Debug, Clone)]
pub struct DeleteOutputModalState {
    pub operation_id: uuid::Uuid,
    pub progress: Option<crate::queue_ops::OutputRemovalProgress>,
    pub job_ids: Vec<String>,
    pub title: String,
    pub display_name: String,
    pub total_bytes: u64,
    pub perm_and_remove: bool,
    pub busy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchReviewAction {
    DeleteOutputs { move_to_trash: bool },
    RevertToOriginal,
    TrashOriginals { allow_permanent_delete: bool },
}

#[derive(Debug, Clone)]
pub struct BatchReviewItem {
    pub job_id: String,
    pub label: String,
    pub token: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct BatchReviewModalState {
    pub action: BatchReviewAction,
    pub items: Vec<BatchReviewItem>,
    pub prev_ok: usize,
    pub prev_total: usize,
    pub other_errors: Vec<String>,
    pub busy: bool,
}

#[derive(Debug, Clone)]
pub struct DequeueJobsModalState {
    pub operation_id: uuid::Uuid,
    pub progress: Option<crate::queue_ops::OutputRemovalProgress>,
    pub job_ids: Vec<String>,
    pub deletable_count: usize,
    pub total_output_bytes: u64,
    pub display_name: String,
    pub busy: bool,
}

impl MediaShackApp {
    pub(in crate::ui) fn render_phase1_modals(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut overlays: Vec<AnyElement> = Vec::new();
        if self.palette.palette_open {
            overlays.push(self.palette.palette_view.clone().into_any_element());
        }
        if self.palette.rename_tab_id.is_some() {
            overlays.push(self.render_rename_tab_modal(cx).into_any_element());
        }
        if self.palette.rename_video_job_id.is_some() {
            overlays.push(self.render_rename_video_modal(cx).into_any_element());
        }
        if self.palette.delete_source_modal.is_some() {
            overlays.push(self.render_delete_source_modal(cx).into_any_element());
        }
        if self.palette.delete_output_modal.is_some() {
            overlays.push(self.render_delete_output_modal(cx).into_any_element());
        }
        if self.palette.dequeue_jobs_modal.is_some() {
            overlays.push(self.render_dequeue_jobs_modal(cx).into_any_element());
        }
        if self.palette.save_name_kind.is_some() {
            overlays.push(self.render_save_name_modal(cx).into_any_element());
        }
        if self.transcode.pending_cleanup_consent.is_some() {
            overlays.push(self.render_cleanup_consent_modal(cx).into_any_element());
        }
        if self.transcode.copy_review.is_some() {
            overlays.push(self.render_copy_review_modal(cx));
        }
        if self.transcode.replace_larger_modal.is_some() {
            overlays.push(self.render_replace_larger_modal(cx).into_any_element());
        }
        if self.transcode.batch_review_modal.is_some() {
            overlays.push(self.render_batch_review_modal(cx).into_any_element());
        }
        if self.transcode.job_edit_id.is_some() {
            overlays.push(self.render_job_edit_modal(cx).into_any_element());
        }
        if self.transcode.batch_resolve_open {
            overlays.push(self.render_batch_resolve_modal(cx).into_any_element());
        }
        if self.confirm_quit_open {
            overlays.push(self.render_confirm_quit_modal(cx).into_any_element());
        }
        overlays
    }
}

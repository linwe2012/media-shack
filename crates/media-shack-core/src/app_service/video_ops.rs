//! AppService façade methods for the Edit workspace (Merge, Rotate & Chapters video operations).

use super::AppService;
use crate::video_ops::{
    analyze_merge_inputs, inspect_hls_input, inspect_video_chapters, run_chapters_operation,
    run_hls_merge_operation, run_merge_operation, ChaptersRequest, HlsInspection, HlsMergeRequest,
    MergePreflightReport, MergeRequest, VideoChaptersInspection, VideoOpProgress, VideoOpResult,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use uuid::Uuid;

impl AppService {
    pub(super) fn require_ffmpeg_and_ffprobe(&self) -> Result<(PathBuf, PathBuf), String> {
        let (ffmpeg_opt, ffprobe_opt) = self.tool_paths();
        let ffmpeg = ffmpeg_opt.ok_or_else(|| {
            "FFmpeg is not configured yet. Locate FFmpeg in Settings → Tools first.".to_string()
        })?;
        let ffprobe = ffprobe_opt.ok_or_else(|| {
            "ffprobe is not configured yet. Locate FFmpeg/ffprobe in Settings → Tools first."
                .to_string()
        })?;
        Ok((ffmpeg, ffprobe))
    }

    pub fn edit_analyze_merge(
        &self,
        input_paths: Vec<String>,
    ) -> Result<MergePreflightReport, String> {
        let (_, ffprobe) = self.require_ffmpeg_and_ffprobe()?;
        Ok(analyze_merge_inputs(&ffprobe, &input_paths))
    }

    pub fn edit_run_merge(
        &self,
        req: MergeRequest,
        on_progress: impl Fn(VideoOpProgress) + Send + Sync,
    ) -> Result<VideoOpResult, String> {
        let (ffmpeg, ffprobe) = self.require_ffmpeg_and_ffprobe()?;
        let op_id = Uuid::new_v4().to_string();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut map) = self.active_video_ops.lock() {
            map.insert(op_id.clone(), cancel_flag.clone());
        }
        let res = run_merge_operation(&ffmpeg, &ffprobe, &op_id, &req, &cancel_flag, &on_progress);
        if let Ok(mut map) = self.active_video_ops.lock() {
            map.remove(&op_id);
        }
        res
    }

    pub fn edit_inspect_chapters(
        &self,
        input_path: String,
    ) -> Result<VideoChaptersInspection, String> {
        let (_, ffprobe) = self.require_ffmpeg_and_ffprobe()?;
        inspect_video_chapters(&ffprobe, &input_path)
    }

    pub fn edit_write_chapters(
        &self,
        req: ChaptersRequest,
        on_progress: impl Fn(VideoOpProgress) + Send + Sync,
    ) -> Result<VideoOpResult, String> {
        let (ffmpeg, ffprobe) = self.require_ffmpeg_and_ffprobe()?;
        let op_id = Uuid::new_v4().to_string();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut map) = self.active_video_ops.lock() {
            map.insert(op_id.clone(), cancel_flag.clone());
        }
        let res =
            run_chapters_operation(&ffmpeg, &ffprobe, &op_id, &req, &cancel_flag, &on_progress);
        if let Ok(mut map) = self.active_video_ops.lock() {
            map.remove(&op_id);
        }
        res
    }

    pub fn edit_inspect_hls(
        &self,
        input_path: String,
        selected_playlist: Option<String>,
    ) -> Result<HlsInspection, String> {
        let (_, ffprobe) = self.require_ffmpeg_and_ffprobe()?;
        inspect_hls_input(&ffprobe, &input_path, selected_playlist.as_deref())
    }

    pub fn edit_run_hls_merge(
        &self,
        req: HlsMergeRequest,
        on_progress: impl Fn(VideoOpProgress) + Send + Sync,
    ) -> Result<VideoOpResult, String> {
        let (ffmpeg, ffprobe) = self.require_ffmpeg_and_ffprobe()?;
        let op_id = Uuid::new_v4().to_string();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut map) = self.active_video_ops.lock() {
            map.insert(op_id.clone(), cancel_flag.clone());
        }
        let res =
            run_hls_merge_operation(&ffmpeg, &ffprobe, &op_id, &req, &cancel_flag, &on_progress);
        if let Ok(mut map) = self.active_video_ops.lock() {
            map.remove(&op_id);
        }
        res
    }

    pub fn edit_cancel_op(&self, op_id: Option<&str>) -> bool {
        let Ok(map) = self.active_video_ops.lock() else {
            return false;
        };
        if let Some(id) = op_id {
            if let Some(flag) = map.get(id) {
                flag.store(true, Ordering::Relaxed);
                return true;
            }
            return false;
        }
        let mut canceled_any = false;
        for flag in map.values() {
            flag.store(true, Ordering::Relaxed);
            canceled_any = true;
        }
        canceled_any
    }
}

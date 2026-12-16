//! Ordered, durable rotations and flips. A predecessor must have a verified
//! receipt or later actions do not run. Publication never overwrites media.
use super::{edit_workspace::require_edit, AppService};
use crate::video_ops::{run_rotate_operation, RotateRequest, VideoOpProgress, VideoOpResult};
use crate::{models::SourceFingerprint, platform::capture_file_identity_with_sampled_blake3};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};
use uuid::Uuid;

pub type EditProgress = Arc<dyn Fn(VideoOpProgress) + Send + Sync + 'static>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditQueueStep {
    pub id: String,
    pub status: String,
    pub request: RotateRequest,
    pub result: Option<VideoOpResult>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Head {
    root: SourceFingerprint,
    path: String,
    identity: SourceFingerprint,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn identity(path: &str, stop: Option<&AtomicBool>) -> Result<SourceFingerprint, String> {
    capture_file_identity_with_sampled_blake3(Path::new(path), stop, None)
}

fn equal(a: &SourceFingerprint, b: &SourceFingerprint) -> bool {
    !a.volume_id.is_empty()
        && !a.file_id.is_empty()
        && a.volume_id == b.volume_id
        && a.file_id == b.file_id
        && a.size_bytes == b.size_bytes
        && a.mtime_ns == b.mtime_ns
        && !a.head_hash.is_empty()
        && a.head_hash == b.head_hash
        && a.sampled_blake3.is_some()
        && a.sampled_blake3 == b.sampled_blake3
}

fn require_clip(conn: &Connection, tab: &str, clip: &str) -> Result<(), String> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM edit_workspace_clips WHERE queue_id=?1 AND source_path=?2)",
        params![tab, clip], |r| r.get(0)).map_err(err)?;
    if exists {
        Ok(())
    } else {
        Err("Add this clip to the Edit tab first.".into())
    }
}

impl AppService {
    fn edit_signal(&self, tab: &str) {
        self.scheduler
            .emit_event("edit_queue_changed", serde_json::json!({ "queue_id": tab }));
    }

    pub(super) fn edit_reconcile_interrupted(&self) -> Result<(), String> {
        self.scheduler.db.lock_conn()?.execute(
            "UPDATE edit_queue_steps SET status=CASE status WHEN 'running' THEN 'interrupted' ELSE 'stopped' END,
             error=CASE status WHEN 'running' THEN 'Output may have been published. Review before clearing.' ELSE NULL END
             WHERE status IN ('running','waiting')", []).map_err(err)?;
        Ok(())
    }

    pub fn edit_queue_steps(&self, tab: &str) -> Result<Vec<EditQueueStep>, String> {
        let conn = self.scheduler.db.lock_conn()?;
        require_edit(&conn, tab)?;
        let mut stmt = conn
            .prepare(
                "SELECT id,status,request_json,result_json,error
            FROM edit_queue_steps WHERE queue_id=?1 ORDER BY position",
            )
            .map_err(err)?;
        let rows = stmt
            .query_map([tab], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get(4)?,
                ))
            })
            .map_err(err)?;
        rows.map(|row| {
            let (id, status, req, res, error) = row.map_err(err)?;
            Ok(EditQueueStep {
                id,
                status,
                request: serde_json::from_str(&req).map_err(err)?,
                result: res
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()
                    .map_err(err)?,
                error,
            })
        })
        .collect()
    }

    pub fn edit_queue_add(
        self: &Arc<Self>,
        req: RotateRequest,
        progress: EditProgress,
    ) -> Result<(), String> {
        self.require_ffmpeg_and_ffprobe()?;
        {
            let conn = self.scheduler.db.lock_conn()?;
            require_edit(&conn, &req.queue_id)?;
            require_clip(&conn, &req.queue_id, &req.input_path)?;
        }
        let source = identity(&req.input_path, None)?;
        let mut workers = self.edit_workers.lock().map_err(err)?;
        if workers
            .get(&req.queue_id)
            .is_some_and(|f| f.load(Ordering::Acquire))
        {
            return Err("Wait for the action to stop before adding another.".into());
        }
        let conn = self.scheduler.db.lock_conn()?;
        require_edit(&conn, &req.queue_id)?;
        require_clip(&conn, &req.queue_id, &req.input_path)?;
        conn.execute("INSERT INTO edit_queue_steps(id,queue_id,position,clip,status,request_json,source_json)
            VALUES (?1,?2,(SELECT COALESCE(MAX(position),-1)+1 FROM edit_queue_steps WHERE queue_id=?2),
            ?3,'waiting',?4,?5)", params![Uuid::new_v4().to_string(),req.queue_id,req.input_path,
            serde_json::to_string(&req).map_err(err)?,serde_json::to_string(&source).map_err(err)?]).map_err(err)?;
        drop(conn);
        self.edit_launch(&mut workers, &req.queue_id, progress)?;
        drop(workers);
        self.edit_signal(&req.queue_id);
        Ok(())
    }

    pub fn edit_queue_stop(&self, tab: &str) -> Result<(), String> {
        let workers = self.edit_workers.lock().map_err(err)?;
        let conn = self.scheduler.db.lock_conn()?;
        require_edit(&conn, tab)?;
        conn.execute(
            "UPDATE edit_queue_steps SET status='stopped' WHERE queue_id=?1 AND status='waiting'",
            [tab],
        )
        .map_err(err)?;
        if let Some(flag) = workers.get(tab) {
            flag.store(true, Ordering::Release);
        }
        drop(conn);
        drop(workers);
        self.edit_signal(tab);
        Ok(())
    }

    pub fn edit_queue_retry(
        self: &Arc<Self>,
        tab: &str,
        progress: EditProgress,
    ) -> Result<(), String> {
        self.require_ffmpeg_and_ffprobe()?;
        let mut workers = self.edit_workers.lock().map_err(err)?;
        if workers.contains_key(tab) {
            return Err("Wait for the current action to finish.".into());
        }
        let conn = self.scheduler.db.lock_conn()?;
        require_edit(&conn, tab)?;
        let interrupted: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM edit_queue_steps
            WHERE queue_id=?1 AND status IN ('interrupted','running'))",
                [tab],
                |r| r.get(0),
            )
            .map_err(err)?;
        if interrupted {
            return Err("Review and clear the interrupted actions before retrying.".into());
        }
        conn.execute(
            "UPDATE edit_queue_steps SET status='waiting', error=NULL
            WHERE queue_id=?1 AND status IN ('stopped','failed')",
            [tab],
        )
        .map_err(err)?;
        drop(conn);
        self.edit_launch(&mut workers, tab, progress)?;
        drop(workers);
        self.edit_signal(tab);
        Ok(())
    }

    pub fn edit_queue_clear(&self, tab: &str) -> Result<(), String> {
        let workers = self.edit_workers.lock().map_err(err)?;
        if workers.contains_key(tab) {
            return Err("Stop the active edit before clearing.".into());
        }
        let conn = self.scheduler.db.lock_conn()?;
        require_edit(&conn, tab)?;
        conn.execute("DELETE FROM edit_queue_steps WHERE queue_id=?1", [tab])
            .map_err(err)?;
        drop(conn);
        drop(workers);
        self.edit_signal(tab);
        Ok(())
    }

    pub fn edit_queue_running(&self, tab: Option<&str>) -> bool {
        self.edit_workers
            .lock()
            .map(|w| tab.map_or_else(|| !w.is_empty(), |id| w.contains_key(id)))
            .unwrap_or(true)
    }

    pub(super) fn edit_queue_stop_for_quit(&self) -> Result<(), String> {
        let workers = self.edit_workers.lock().map_err(err)?;
        self.scheduler
            .db
            .lock_conn()?
            .execute(
                "UPDATE edit_queue_steps SET status='stopped' WHERE status='waiting'",
                [],
            )
            .map_err(err)?;
        for flag in workers.values() {
            flag.store(true, Ordering::Release);
        }
        Ok(())
    }

    fn edit_launch(
        self: &Arc<Self>,
        workers: &mut std::collections::HashMap<String, Arc<AtomicBool>>,
        tab: &str,
        progress: EditProgress,
    ) -> Result<(), String> {
        if workers.contains_key(tab) {
            return Ok(());
        }
        if self.scheduler.update_holds_admissions() {
            return Err("Edit work cannot start while the app is updating.".into());
        }
        let (svc, id, key) = (self.clone(), tab.to_owned(), tab.to_owned());
        let stop = Arc::new(AtomicBool::new(false));
        workers.insert(id.clone(), stop.clone());
        if let Err(e) = std::thread::Builder::new()
            .name("media-shack-edit".into())
            .spawn(move || svc.edit_work(&id, stop, progress))
        {
            workers.remove(&key);
            return Err(format!(
                "Couldn't start the Edit queue. Retry the waiting actions: {e}"
            ));
        }
        Ok(())
    }

    fn edit_work(self: Arc<Self>, tab: &str, stop: Arc<AtomicBool>, progress: EditProgress) {
        loop {
            let item = {
                let Ok(mut workers) = self.edit_workers.lock() else {
                    return;
                };
                let next = if stop.load(Ordering::Acquire) {
                    Ok(None)
                } else {
                    self.edit_claim(tab)
                };
                match next {
                    Ok(Some(row)) => row,
                    _ => {
                        workers.remove(tab);
                        break;
                    }
                }
            };
            self.edit_signal(tab);
            let (id, req, root) = item;
            let mut published = false;
            let result = self.edit_execute(&id, &req, &root, &stop, &progress, &mut published);
            let persisted =
                self.edit_finish(tab, &id, result, stop.load(Ordering::Acquire), published);
            self.edit_signal(tab);
            if persisted.is_err() {
                if let Ok(mut w) = self.edit_workers.lock() {
                    w.remove(tab);
                }
                break;
            }
        }
        self.edit_signal(tab);
    }

    fn edit_claim(&self, tab: &str) -> Result<Option<(String, String, String)>, String> {
        let conn = self.scheduler.db.lock_conn()?;
        let row: Option<(String, String, String, String)> = conn
            .query_row(
                "SELECT id,request_json,source_json,status FROM edit_queue_steps
             WHERE queue_id=?1 AND status<>'completed' ORDER BY position LIMIT 1",
                [tab],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(err)?;
        let Some((id, req, root, status)) = row else {
            return Ok(None);
        };
        if status != "waiting" {
            return Ok(None);
        }
        conn.execute(
            "UPDATE edit_queue_steps SET status='running' WHERE id=?1",
            [&id],
        )
        .map_err(err)?;
        Ok(Some((id, req, root)))
    }

    fn edit_execute(
        &self,
        id: &str,
        req: &str,
        root: &str,
        stop: &Arc<AtomicBool>,
        progress: &EditProgress,
        published: &mut bool,
    ) -> Result<(String, VideoOpResult, Head), String> {
        let mut req: RotateRequest = serde_json::from_str(req).map_err(err)?;
        let expected: SourceFingerprint = serde_json::from_str(root).map_err(err)?;
        let clip = req.input_path.clone();
        let prev: Option<String> = {
            let conn = self.scheduler.db.lock_conn()?;
            // A workspace mode switch does not change the stable owner of accepted work.
            // The exact clip reference and expected fingerprints must still match.
            require_clip(&conn, &req.queue_id, &clip)?;
            conn.query_row(
                "SELECT head_json FROM edit_workspace_heads WHERE queue_id=?1 AND clip=?2",
                params![req.queue_id, clip],
                |r| r.get(0),
            )
            .optional()
            .map_err(err)?
        };
        let root = identity(&clip, Some(stop))?;
        if !equal(&expected, &root) {
            return Err("The source changed after this action was queued.".into());
        }
        let mut input = root.clone();
        if let Some(raw) = prev {
            let prev: Head = serde_json::from_str(&raw).map_err(err)?;
            input = identity(&prev.path, Some(stop))?;
            if !equal(&prev.root, &root) || !equal(&prev.identity, &input) {
                return Err(
                    "The source or previous edit output changed. No later edit was run.".into(),
                );
            }
            req.input_path = prev.path;
        }
        let (ffmpeg, probe) = self.require_ffmpeg_and_ffprobe()?;
        let result = run_rotate_operation(&ffmpeg, &probe, id, &req, stop, &|p| {
            if p.percent < 100.0 {
                progress(p);
            }
        })?;
        *published = true;
        if !equal(&input, &identity(&req.input_path, None)?)
            || !equal(&root, &identity(&clip, None)?)
        {
            return Err(
                "Input changed during the edit. Review the resulting file before proceeding."
                    .into(),
            );
        }
        let head = Head {
            root,
            path: result.output_path.clone(),
            identity: identity(&result.output_path, None)?,
        };
        Ok((clip, result, head))
    }

    fn edit_finish(
        &self,
        tab: &str,
        id: &str,
        result: Result<(String, VideoOpResult, Head), String>,
        stopped: bool,
        published: bool,
    ) -> Result<(), String> {
        let mut conn = self.scheduler.db.lock_conn()?;
        let tx = conn.transaction().map_err(err)?;
        match result {
            Ok((clip, result, head)) => {
                tx.execute(
                    "INSERT INTO edit_workspace_heads(queue_id,clip,head_json) VALUES (?1,?2,?3)
                    ON CONFLICT(queue_id,clip) DO UPDATE SET head_json=excluded.head_json",
                    params![tab, clip, serde_json::to_string(&head).map_err(err)?],
                )
                .map_err(err)?;
                tx.execute(
                    "UPDATE edit_queue_steps SET status='completed',result_json=?2 WHERE id=?1",
                    params![id, serde_json::to_string(&result).map_err(err)?],
                )
                .map_err(err)?;
            }
            Err(e) => {
                let (status, e) = if published {
                    (
                        "interrupted",
                        format!("Output was written but could not be accepted: {e}"),
                    )
                } else if stopped {
                    ("stopped", "Stopped before completion.".to_string())
                } else {
                    ("failed", e)
                };
                tx.execute(
                    "UPDATE edit_queue_steps SET status=?2,error=?3 WHERE id=?1",
                    params![id, status, e],
                )
                .map_err(err)?;
            }
        }
        tx.commit().map_err(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ContainerFormat, TabType, VideoTransform};
    use crate::video_ops::RotateMode;
    use std::{
        fs,
        process::Command,
        time::{Duration, Instant},
    };

    fn fixture() -> (tempfile::TempDir, Arc<AppService>, String) {
        let temp = tempfile::tempdir().unwrap();
        let svc = Arc::new(AppService::new_for_test(temp.path().join("settings")).unwrap());
        let tab = svc
            .create_queue_tab(Some("Edit fixture".into()), Some(TabType::Edit))
            .unwrap();
        (temp, svc, tab.id)
    }

    fn request(tab: &str, file: &Path, dest: &Path, transform: VideoTransform) -> RotateRequest {
        RotateRequest {
            queue_id: tab.into(),
            input_path: file.to_string_lossy().into_owned(),
            output_path: Some(dest.to_string_lossy().into_owned()),
            transform,
            mode: RotateMode::BakePixels,
            container: ContainerFormat::Mkv,
        }
    }

    fn stopped(svc: &AppService, tab: &str) -> Vec<EditQueueStep> {
        let start = Instant::now();
        while svc.edit_queue_running(Some(tab)) {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "edit queue did not finish"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        svc.edit_queue_steps(tab).unwrap()
    }

    #[test]
    fn edit_workspace_interruption_is_not_an_implicit_retry() {
        let (temp, svc, tab) = fixture();
        let src = temp.path().join("dummy.mkv");
        fs::write(&src, b"synthetic bytes for state test, not media").unwrap();
        svc.edit_add_local_clips(&tab, &[src.to_string_lossy().into_owned()])
            .unwrap();
        let req = request(
            &tab,
            &src,
            &temp.path().join("out.mkv"),
            VideoTransform::Rotate90Cw,
        );
        let conn = svc.scheduler.db.lock_conn().unwrap();
        for (i, state) in ["running", "waiting"].into_iter().enumerate() {
            conn.execute("INSERT INTO edit_queue_steps (id,queue_id,position,clip,status,request_json,source_json)
                VALUES (?1,?2,?3,?4,?5,?6,?7)",params![i.to_string(),tab,i,req.input_path,state,
                serde_json::to_string(&req).unwrap(),
                serde_json::to_string(&identity(&req.input_path,None).unwrap()).unwrap()]).unwrap();
        }
        drop(conn);
        svc.edit_reconcile_interrupted().unwrap();
        let states: Vec<_> = svc
            .edit_queue_steps(&tab)
            .unwrap()
            .into_iter()
            .map(|s| s.status)
            .collect();
        assert_eq!(states, vec!["interrupted", "stopped"]);
        assert!(svc.edit_claim(&tab).unwrap().is_none());
        assert!(!temp.path().join("out.mkv").exists());
    }

    #[test]
    #[ignore = "opt-in real FFmpeg/ffprobe with libx265 installed"]
    fn edit_workspace_real_rotate_flip_preserves_sources_and_blocks_changed_receipt() {
        let (temp, svc, tab) = fixture();
        let ffmpeg =
            std::env::var("MEDIA_SHACK_TEST_FFMPEG").unwrap_or_else(|_| "/usr/bin/ffmpeg".into());
        let ffprobe =
            std::env::var("MEDIA_SHACK_TEST_FFPROBE").unwrap_or_else(|_| "/usr/bin/ffprobe".into());
        assert!(svc
            .locate_ffmpeg_tools(Some(&ffmpeg), Some(&ffprobe), None, false)
            .unwrap()
            .capabilities
            .is_some());
        let src = temp.path().join("original.mkv");
        let rot = temp.path().join("rotated.mkv");
        let flip = temp.path().join("flipped.mkv");
        let third = temp.path().join("third.mkv");
        assert!(Command::new(&ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x240:rate=10",
                "-t",
                "0.6",
                "-c:v",
                "mpeg4"
            ])
            .arg(&src)
            .status()
            .unwrap()
            .success());
        let original = fs::read(&src).unwrap();
        svc.edit_add_local_clips(&tab, &[src.to_string_lossy().into_owned()])
            .unwrap();
        svc.edit_queue_add(
            request(&tab, &src, &rot, VideoTransform::Rotate90Cw),
            Arc::new(|_| {}),
        )
        .unwrap();
        svc.edit_queue_add(
            request(&tab, &src, &flip, VideoTransform::FlipHorizontal),
            Arc::new(|_| {}),
        )
        .unwrap();
        let states = stopped(&svc, &tab);
        assert!(
            states.iter().all(|row| row.status == "completed"),
            "{states:?}"
        );
        let dimensions = |path: &Path| {
            let out = Command::new(&ffprobe)
                .args([
                    "-v",
                    "error",
                    "-select_streams",
                    "v:0",
                    "-show_entries",
                    "stream=width,height",
                    "-of",
                    "csv=p=0:s=x",
                ])
                .arg(path)
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        assert_eq!(dimensions(&rot), "240x320");
        assert_eq!(
            dimensions(&flip),
            "240x320",
            "Flip must consume the rotated output"
        );
        assert_eq!(fs::read(&src).unwrap(), original);
        fs::write(&flip, b"externally changed predecessor").unwrap();
        svc.edit_queue_add(
            request(&tab, &src, &third, VideoTransform::Rotate180),
            Arc::new(|_| {}),
        )
        .unwrap();
        let states = stopped(&svc, &tab);
        assert_eq!(states.last().unwrap().status, "failed");
        assert!(states
            .last()
            .unwrap()
            .error
            .as_deref()
            .unwrap()
            .contains("previous edit output changed"));
        assert!(!third.exists());
        assert_eq!(fs::read(src).unwrap(), original);
    }
}

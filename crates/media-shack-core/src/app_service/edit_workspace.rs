//! Edit tabs have an explicit, persistent workset of references, not transcode jobs.
use super::{new_default_tab, AppService};
use crate::db::Database;
use crate::models::{JobStatus, QueueTab, TabType};
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;
use std::path::Path;
use uuid::Uuid;

fn sql(e: rusqlite::Error) -> String {
    e.to_string()
}

pub(super) fn require_edit(conn: &rusqlite::Connection, id: &str) -> Result<(), String> {
    let mode: Option<String> = conn
        .query_row("SELECT tab_type FROM queues WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(sql)?;
    if matches!(mode.as_deref(), Some("edit" | "video_tools")) {
        Ok(())
    } else {
        Err("The destination is no longer an Edit tab.".into())
    }
}

fn append(conn: &rusqlite::Connection, tab: &str, path: &str) -> Result<bool, String> {
    conn.execute(
        "INSERT INTO edit_workspace_clips(queue_id, source_path, position)
         VALUES (?1, ?2, (SELECT COALESCE(MAX(position), -1) + 1
             FROM edit_workspace_clips WHERE queue_id = ?1))
         ON CONFLICT(queue_id, source_path) DO NOTHING",
        params![tab, path],
    )
    .map(|n| n == 1)
    .map_err(sql)
}

impl AppService {
    pub fn edit_workspace_clips(&self, tab: &str) -> Result<Vec<String>, String> {
        let conn = self.scheduler.db.lock_conn()?;
        require_edit(&conn, tab)?;
        let mut stmt = conn
            .prepare(
                "SELECT source_path FROM edit_workspace_clips
                      WHERE queue_id = ?1 ORDER BY position",
            )
            .map_err(sql)?;
        let rows = stmt.query_map([tab], |r| r.get(0)).map_err(sql)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(sql)
    }

    /// Explicit local file-picker/drop only, never recursive indexing or network URLs.
    pub fn edit_add_local_clips(&self, tab: &str, paths: &[String]) -> Result<(), String> {
        if crate::ui_test_window::is_active() {
            return Err("Local files cannot be added in the isolated test window.".into());
        }
        for path in paths {
            let p = Path::new(path);
            if !p.is_absolute() || !p.metadata().map(|m| m.is_file()).unwrap_or(false) {
                return Err("Choose an existing local file.".into());
            }
        }
        let mut conn = self.scheduler.db.lock_conn()?;
        let tx = conn.transaction().map_err(sql)?;
        require_edit(&tx, tab)?;
        for path in paths {
            append(&tx, tab, path)?;
        }
        tx.commit().map_err(sql)?;
        drop(conn);
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    /// Move only a working-set reference and its receipt, never a media file.
    pub fn edit_move_clip(&self, source: &str, dest: &str, path: &str) -> Result<(), String> {
        if source == dest {
            return Err("Choose a different Edit tab.".into());
        }
        let workers = self.edit_workers.lock().map_err(|e| e.to_string())?;
        let mut conn = self.scheduler.db.lock_conn()?;
        let tx = conn.transaction().map_err(sql)?;
        require_edit(&tx, source)?;
        require_edit(&tx, dest)?;
        let pending: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM edit_queue_steps WHERE queue_id IN (?1,?2)
             AND clip=?3 AND status<>'completed')",
                params![source, dest, path],
                |r| r.get(0),
            )
            .map_err(sql)?;
        if pending {
            return Err("Finish or clear this clip's queued actions before moving it.".into());
        }
        let present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM edit_workspace_clips WHERE queue_id=?1 AND source_path=?2)",
            params![source,path], |r| r.get(0)
        ).map_err(sql)?;
        if !present {
            return Err("This clip is no longer in the source tab.".into());
        }
        if !append(&tx, dest, path)? {
            return Err("This clip is already in that tab. Both worksets were kept.".into());
        }
        tx.execute(
            "UPDATE edit_workspace_heads SET queue_id=?2 WHERE queue_id=?1 AND clip=?3",
            params![source, dest, path],
        )
        .map_err(sql)?;
        tx.execute(
            "DELETE FROM edit_workspace_clips WHERE queue_id=?1 AND source_path=?2",
            params![source, path],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
        drop(conn);
        drop(workers);
        self.scheduler.emit_snapshot_changed();
        Ok(())
    }

    /// New tab and exact selection are committed together, or neither is.
    pub fn edit_forward_jobs(
        &self,
        from: &str,
        target: Option<&str>,
        name: Option<&str>,
        ids: &[String],
        use_output: bool,
    ) -> Result<QueueTab, String> {
        if ids.is_empty() {
            return Err("Select at least one clip.".into());
        }
        let db = &self.scheduler.db;
        let source = db.get_queue(from)?.ok_or("Source tab no longer exists.")?;
        let mut dest = if let Some(id) = target {
            db.get_queue(id)?
                .ok_or("Destination tab no longer exists.")?
        } else {
            let label = name
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{} · Edit", source.name));
            new_default_tab(Uuid::new_v4().to_string(), label, 0, TabType::Edit)
        };
        let repair = if use_output {
            self.get_tab_repair_items()
        } else {
            Default::default()
        };
        let mut seen = HashSet::new();
        let mut chosen = Vec::new();
        for id in ids.iter().filter(|id| seen.insert(id.as_str())) {
            let job = db
                .get_job(id)?
                .filter(|j| j.queue_id == from)
                .ok_or("A selected clip no longer belongs to the source tab.")?;
            let path = if use_output {
                let available = repair
                    .get(id)
                    .and_then(|r| r.output_path.clone())
                    .or_else(|| {
                        (job.status == JobStatus::Completed).then(|| job.destination_path.clone())
                    });
                available.filter(|out| Path::new(out).is_file()).ok_or(
                    "A selected output is no longer available. Choose the original explicitly if that is what you want to edit.",
                )?
            } else {
                job.source_path.clone()
            };
            chosen.push((job, path));
        }
        let mut conn = db.lock_conn()?;
        let tx = conn.transaction().map_err(sql)?;
        if target.is_some() {
            require_edit(&tx, &dest.id)?;
        } else {
            dest.tab_order = tx
                .query_row(
                    "SELECT COALESCE(MAX(tab_order), -1) + 1 FROM queues",
                    [],
                    |r| r.get(0),
                )
                .map_err(sql)?;
            if name.is_none_or(|value| value.trim().is_empty()) {
                let base = dest.name.clone();
                let mut suffix = 2u32;
                while tx
                    .query_row(
                        "SELECT EXISTS(SELECT 1 FROM queues WHERE name = ?1)",
                        [&dest.name],
                        |r| r.get::<_, bool>(0),
                    )
                    .map_err(sql)?
                {
                    dest.name = format!("{base} {suffix}");
                    suffix = suffix.checked_add(1).ok_or("Too many Edit tabs.")?;
                }
            }
            Database::upsert_queue_locked(&tx, &dest)?;
        }
        for (job, path) in chosen {
            let still_present: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM jobs WHERE id = ?1 AND queue_id = ?2
                   AND source_path = ?3 AND (?6 = 0 OR (status = ?4 AND destination_path = ?5)))",
                    params![
                        job.id,
                        from,
                        job.source_path,
                        serde_json::to_string(&job.status)
                            .map_err(|e| e.to_string())?
                            .trim_matches('"'),
                        job.destination_path,
                        use_output
                    ],
                    |r| r.get(0),
                )
                .map_err(sql)?;
            if !still_present {
                return Err("A selected clip changed. Select it again.".into());
            }
            append(&tx, &dest.id, &path)?;
        }
        tx.commit().map_err(sql)?;
        drop(conn);
        self.scheduler.emit_snapshot_changed();
        Ok(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_workspace_forward_is_scoped_and_atomic() {
        let tmp = tempfile::tempdir().unwrap();
        let svc = AppService::new_for_test(tmp.path().to_owned()).unwrap();
        let db = &svc.scheduler.db;
        let source = db.list_queues().unwrap().remove(0);
        let other = svc
            .create_queue_tab(Some("Other".into()), Some(TabType::Encode))
            .unwrap();
        let make_job = |q: &QueueTab, name: &str| {
            let mut job = super::super::build_mock_job(
                &q.id,
                "b1",
                1,
                name,
                "h264",
                320,
                240,
                1.,
                1000,
                1000,
                JobStatus::Listed,
                &q.recipe,
                0,
            );
            job.id = uuid::Uuid::new_v4().to_string();
            db.upsert_job(&job).unwrap();
            job
        };
        let chosen = make_job(&source, "selected.mp4");
        let unrelated = make_job(&source, "not-selected.mp4");
        let foreign = make_job(&other, "foreign.mp4");
        assert!(svc
            .edit_forward_jobs(
                &source.id,
                None,
                None,
                &[chosen.id.clone(), foreign.id],
                false
            )
            .is_err());
        assert!(
            svc.edit_forward_jobs(&source.id, None, None, &[chosen.id.clone()], true)
                .is_err(),
            "an explicitly requested output does not silently fall back to the original"
        );
        assert_eq!(db.list_queues().unwrap().len(), 2);
        let edit = svc
            .forward_resources_to_tab_with_options(
                &source.id,
                None,
                Some("My Edit"),
                Some(TabType::Edit),
                &[chosen.id.clone()],
                false,
            )
            .unwrap();
        assert_eq!(edit.name, "My Edit");
        assert!(db.list_jobs_for_queue(&edit.id).unwrap().is_empty());
        svc.edit_forward_jobs(
            &source.id,
            Some(&edit.id),
            None,
            &[chosen.id.clone()],
            false,
        )
        .unwrap();
        assert_eq!(
            svc.edit_workspace_clips(&edit.id).unwrap(),
            vec![chosen.source_path.clone()]
        );
        let edit_2 = svc
            .create_queue_tab(Some("Edit 2".into()), Some(TabType::Edit))
            .unwrap();
        assert!(svc.edit_workspace_clips(&edit_2.id).unwrap().is_empty());
        assert!(svc
            .edit_forward_jobs(&source.id, Some(&other.id), None, &[chosen.id], false)
            .is_err());
        assert_eq!(db.list_jobs_for_queue(&source.id).unwrap().len(), 2);
        assert!(db.get_job(&unrelated.id).unwrap().is_some());
        let reopened = AppService::new_for_test(tmp.path().to_owned()).unwrap();
        assert_eq!(
            reopened.edit_workspace_clips(&edit.id).unwrap(),
            vec![chosen.source_path]
        );
    }
}

//! Read-only comparison of catalog duplicates that need not be queue jobs.
//! A location and a current review edge, never a client path, authorize each read.

use super::AppService;
use crate::duplicates::{DuplicateGroup, DuplicateMember};
use crate::platform::capture_file_identity;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DuplicateFrameTarget {
    pub file_key: String,
    pub location_id: String,
    pub edge_id: String,
    pub volume_id: String,
    pub os_file_id: String,
}

impl DuplicateFrameTarget {
    pub fn for_member(group: &DuplicateGroup, member: &DuplicateMember) -> Option<Self> {
        let e = &member.entry;
        let edge = group
            .edges
            .iter()
            .find(|edge| edge.file_key_a == e.file_key || edge.file_key_b == e.file_key)?;
        Some(Self {
            file_key: e.file_key.clone(),
            location_id: e.location_id.clone(),
            edge_id: edge.id.clone(),
            volume_id: e.volume_id.clone(),
            os_file_id: e.os_file_id.clone(),
        })
    }
}

#[derive(PartialEq)]
struct ReviewedMedia {
    path: PathBuf,
    media_type: String,
    size: u64,
    mtime: i64,
    head: String,
}

const CHANGED: &str = "This copy changed. Rescan its folder and review the current duplicates.";

impl AppService {
    fn reviewed_duplicate_media(
        &self,
        target: &DuplicateFrameTarget,
    ) -> Result<ReviewedMedia, String> {
        let media = self.scheduler.db.lock_conn()?.query_row(
            "SELECT fl.path, a.media_type, f.size_bytes, f.mtime_ns, f.head_hash
             FROM file_locations fl
             JOIN media_files f ON f.file_key = fl.file_key
             JOIN media_assets a ON a.asset_id = f.asset_id
             JOIN similarity_edges e ON e.id = ?3
             WHERE fl.location_id = ?1 AND fl.file_key = ?2
               AND fl.is_current = 1 AND fl.is_online = 1
               AND f.volume_id = ?4 AND f.os_file_id = ?5
               AND e.review_status <> 'dismissed'
               AND (e.file_key_a = f.file_key OR e.file_key_b = f.file_key)
               AND e.file_key_a <> e.file_key_b
               AND EXISTS (SELECT 1 FROM file_locations other
                 WHERE other.file_key = CASE WHEN e.file_key_a = f.file_key
                     THEN e.file_key_b ELSE e.file_key_a END
                   AND other.is_current = 1)",
            params![target.location_id, target.file_key, target.edge_id,
                    target.volume_id, target.os_file_id],
            |row| Ok(ReviewedMedia {
                path: PathBuf::from(row.get::<_, String>(0)?),
                media_type: row.get(1)?,
                size: row.get(2)?,
                mtime: row.get(3)?,
                head: row.get(4)?,
            }),
        ).optional().map_err(|e| e.to_string())?.ok_or_else(||
            "This copy is offline or no longer in the review. Reconnect it or refresh duplicates.".to_string())?;
        let fp = capture_file_identity(&media.path).map_err(|e| {
            format!("Cannot open this copy. Reconnect it or rescan its folder: {e}")
        })?;
        if fp.file_id != target.os_file_id
            || fp.volume_id != target.volume_id
            || fp.size_bytes != media.size
            || fp.mtime_ns != media.mtime
            || fp.head_hash != media.head
        {
            return Err(CHANGED.into());
        }
        Ok(media)
    }

    fn read_duplicate_frame(
        &self,
        target: &DuplicateFrameTarget,
        decode: impl FnOnce(&Path, &str) -> Result<Vec<u8>, String>,
    ) -> Result<Vec<u8>, String> {
        let verified = self.reviewed_duplicate_media(target)?;
        let bytes = decode(&verified.path, &verified.media_type)?;
        // Do not serve a stale frame if a move, rescan or dismissal raced the decoder.
        if self.reviewed_duplicate_media(target)? != verified {
            return Err(CHANGED.into());
        }
        Ok(bytes)
    }

    pub fn duplicate_comparison_frame(
        &self,
        target: &DuplicateFrameTarget,
        timestamp_secs: f64,
    ) -> Result<Vec<u8>, String> {
        if !timestamp_secs.is_finite() || timestamp_secs < 0.0 {
            return Err("Choose a valid comparison time.".into());
        }
        self.read_duplicate_frame(target, |path, kind| match kind {
            "image" => {
                let image = image::open(crate::catalog::to_long_fs_path(path))
                    .map_err(|e| format!("Cannot read this image: {e}"))?;
                let scaled = image.thumbnail(960, 960).to_rgb8();
                let mut bytes = Vec::new();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 90)
                    .encode_image(&scaled)
                    .map_err(|e| e.to_string())?;
                Ok(bytes)
            }
            "video" => {
                let (ffmpeg, _) = self.tool_paths();
                let ffmpeg = ffmpeg.ok_or("Set up FFmpeg in Settings to compare video frames.")?;
                self.scheduler
                    .previews
                    .decode_comparison_frame(&ffmpeg, path, timestamp_secs, false)
                    .map_err(|e| format!("Could not read this frame. Try an earlier time. {e}"))
            }
            _ => Err("Frame comparison requires a video or image.".into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::duplicates::{detect_exact_duplicates, list_duplicate_groups};
    use std::sync::{atomic::AtomicBool, Arc};

    fn fixture(media: &Path, svc: &AppService) -> (DuplicateFrameTarget, PathBuf) {
        let second = media.with_file_name(format!(
            "second.{}",
            media.extension().unwrap().to_str().unwrap()
        ));
        std::fs::copy(media, &second).unwrap();
        let db = &svc.scheduler.db;
        for path in [media, &second] {
            crate::catalog::ensure_path_in_catalog(db, path, None).unwrap();
        }
        assert_eq!(
            detect_exact_duplicates(db, false, 1, &Arc::new(AtomicBool::new(false)))
                .unwrap()
                .0,
            1
        );
        let groups = list_duplicate_groups(db, None).unwrap();
        let target = DuplicateFrameTarget::for_member(&groups[0], &groups[0].members[0]).unwrap();
        assert!(db.list_all_jobs().unwrap().is_empty());
        (target, PathBuf::from(&groups[0].members[0].entry.path))
    }

    #[test]
    fn catalog_only_image_requires_its_current_location_identity_and_review_edge() {
        let dir = tempfile::tempdir().unwrap();
        let svc = AppService::new_for_test(dir.path().join("app")).unwrap();
        let image = dir.path().join("frame.png");
        image::RgbImage::from_pixel(48, 32, image::Rgb([27, 71, 143]))
            .save(&image)
            .unwrap();
        let (target, path) = fixture(&image, &svc);
        let bytes = svc.duplicate_comparison_frame(&target, 0.0).unwrap();
        assert!(image::load_from_memory(&bytes).is_ok());
        for ts in [-1.0, f64::NAN, f64::INFINITY] {
            assert!(svc.duplicate_comparison_frame(&target, ts).is_err());
        }
        for changed in [
            DuplicateFrameTarget {
                location_id: "other".into(),
                ..target.clone()
            },
            DuplicateFrameTarget {
                edge_id: "other".into(),
                ..target.clone()
            },
            DuplicateFrameTarget {
                os_file_id: "other".into(),
                ..target.clone()
            },
            DuplicateFrameTarget {
                file_key: "other".into(),
                ..target.clone()
            },
        ] {
            assert!(svc.duplicate_comparison_frame(&changed, 0.0).is_err());
        }
        let conn = svc.scheduler.db.lock_conn().unwrap();
        conn.execute(
            "UPDATE file_locations SET is_online = 0 WHERE location_id = ?1",
            [&target.location_id],
        )
        .unwrap();
        drop(conn);
        assert!(svc.duplicate_comparison_frame(&target, 0.0).is_err());
        svc.scheduler
            .db
            .lock_conn()
            .unwrap()
            .execute(
                "UPDATE file_locations SET is_online = 1 WHERE location_id = ?1",
                [&target.location_id],
            )
            .unwrap();
        assert!(svc
            .read_duplicate_frame(&target, |read_path, _| {
                assert_eq!(read_path, path);
                svc.duplicates_dismiss_edge(&target.edge_id)?;
                Ok(vec![1])
            })
            .is_err());
        assert!(svc.duplicate_comparison_frame(&target, 0.0).is_err());
    }

    #[test]
    fn catalog_comparison_drops_a_replacement_inode_even_when_bytes_and_mtime_match() {
        let dir = tempfile::tempdir().unwrap();
        let svc = AppService::new_for_test(dir.path().join("app")).unwrap();
        let image = dir.path().join("frame.png");
        image::RgbImage::from_pixel(48, 32, image::Rgb([27, 71, 143]))
            .save(&image)
            .unwrap();
        let (target, path) = fixture(&image, &svc);
        let saved = dir.path().join("saved.png");
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(
            svc.read_duplicate_frame(&target, |p, _| {
                std::fs::rename(p, &saved).unwrap();
                std::fs::copy(&saved, p).unwrap();
                std::fs::File::options()
                    .write(true)
                    .open(p)
                    .unwrap()
                    .set_modified(before)
                    .unwrap();
                Ok(vec![1])
            })
            .unwrap_err(),
            CHANGED
        );
        assert!(svc.duplicate_comparison_frame(&target, 0.0).is_err());
        assert_eq!(
            std::fs::read(&path).unwrap(),
            std::fs::read(&saved).unwrap()
        );
    }

    #[test]
    #[ignore = "opt-in synthetic video with FFmpeg/ffprobe"]
    fn catalog_only_duplicate_video_decodes_without_a_queue_job() {
        let dir = tempfile::tempdir().unwrap();
        let svc = AppService::new_for_test(dir.path().join("app")).unwrap();
        let ffmpeg =
            std::env::var("MEDIA_SHACK_TEST_FFMPEG").unwrap_or_else(|_| "/usr/bin/ffmpeg".into());
        let probe =
            std::env::var("MEDIA_SHACK_TEST_FFPROBE").unwrap_or_else(|_| "/usr/bin/ffprobe".into());
        assert!(svc
            .locate_ffmpeg_tools(Some(&ffmpeg), Some(&probe), None, false)
            .unwrap()
            .capabilities
            .is_some());
        let video = dir.path().join("sample.mp4");
        assert!(std::process::Command::new(&ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=10",
                "-t",
                "1",
                "-c:v",
                "mpeg4",
            ])
            .arg(&video)
            .status()
            .unwrap()
            .success());
        let (target, _) = fixture(&video, &svc);
        let a = svc.duplicate_comparison_frame(&target, 0.0).unwrap();
        let b = svc.duplicate_comparison_frame(&target, 0.5).unwrap();
        assert_ne!(a, b);
        assert_eq!(image::load_from_memory(&a).unwrap().width(), 320);
    }
}

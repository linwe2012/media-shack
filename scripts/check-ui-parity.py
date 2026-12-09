#!/usr/bin/env python3
"""Lightweight machine-checked parity guard between Tauri (ui/src/) and GPUI (crates/media-shack-gpui/src/).

Checks that key shared core workflows are referenced in both frontends unless explicitly
marked frontend-specific. Intended to run in CI and pre-commit hooks.
"""

from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
TAURI_UI = ROOT / "ui" / "src"
TAURI_RS = ROOT / "src-tauri" / "src"
GPUI_SRC = ROOT / "crates" / "media-shack-gpui" / "src"

# (capability_name, tauri_patterns, gpui_patterns)
# Verified against src-tauri/src/ (+ ui/src/) and crates/media-shack-gpui/src/.
SHARED_CAPABILITIES = [
    # Core AppService facade wiring
    ("app_service_facade", ["AppService::new"], ["AppService::new"]),
    # Queue lifecycle, scheduling, retry, and suspend/resume
    ("start_queue", ["start_queue"], ["start_queue"]),
    ("enqueue_dequeue_jobs", ["enqueue_jobs", "dequeue_jobs_with_cleanup"], ["enqueue_jobs", "dequeue_jobs_with_cleanup"]),
    ("retry_jobs", ["retry_jobs", "retry_jobs_tolerant", "retry_job_with_preset"], ["retry_jobs", "retry_jobs_tolerant", "retry_job_with_preset"]),
    ("suspend_resume_encode", ["suspend_job_encode", "resume_job_encode", "stop_all_queue_jobs"], ["suspend_job_encode", "resume_job_encode", "stop_all_queue_jobs"]),
    ("queue_concurrency_and_recovery", ["set_parallel_encode_limit", "set_queue_recovery_settings"], ["set_parallel_encode_limit", "set_queue_recovery_settings"]),
    ("queue_preflight_and_drive_status", ["check_queue_preflight", "check_tab_drive_status"], ["check_queue_preflight", "check_tab_drive_status"]),
    # Staged publish, file ops, cleanup, and preview/comparison
    ("staged_publish_resolution", ["resolve_staged_publish", "get_staged_output_info", "reveal_staged_file"], ["resolve_staged_publish", "get_staged_output_info", "reveal_staged_file"]),
    ("source_file_management", ["rename_job_source", "delete_job_sources", "delete_job_outputs"], ["rename_job_source", "delete_job_sources", "delete_job_outputs"]),
    ("cleanup_and_replace_original", ["get_cleanup_candidates", "replace_original_with_completed_output"], ["get_cleanup_candidates", "replace_original_with_completed_output"]),
    ("sample_and_comparison", ["request_sample_preview", "get_job_comparison_availability"], ["request_sample_preview", "get_job_comparison_availability"]),
    ("close_confirmation", ["check_close_status", "stop_for_quit"], ["check_close_status", "stop_for_quit"]),
    # Organize, tagging, faces, trash plan, repair report, catalog transcode
    ("tab_organize_and_decisions", ["tab_get_organize_overview", "set_job_decision"], ["tab_get_organize_overview", "set_job_decision"]),
    ("tab_tagging_and_suggestions", ["tab_tag_resources", "tab_untag_resource", "tab_suggest_tags"], ["tab_tag_resources", "tab_untag_resource", "tab_suggest_tags"]),
    ("tab_face_grouping", ["tab_run_face_grouping", "tab_label_face_and_tag"], ["tab_run_face_grouping", "tab_label_face_and_tag"]),
    ("tab_move_by_tag", ["tab_move_by_tag"], ["tab_move_by_tag"]),
    ("tab_trash_plan", ["preview_tab_trash", "execute_tab_trash_plan"], ["preview_tab_trash", "execute_tab_trash_plan"]),
    ("export_tab_repair_report", ["export_tab_repair_report"], ["export_tab_repair_report"]),
    ("transcode_from_catalog", ["transcode_enqueue_from_catalog"], ["transcode_enqueue_from_catalog"]),
    # Background tasks, cache, tools, resources, and updater
    ("background_task_center", ["tasks_get_policy", "tasks_save_policy", "tasks_list", "tasks_stop_category"], ["tasks_get_policy", "tasks_save_policy", "tasks_list", "tasks_stop_category"]),
    ("cache_management", ["get_cache_overview", "save_cache_preferences", "clear_cache_category"], ["get_cache_overview", "save_cache_preferences", "clear_cache_category"]),
    ("ffmpeg_tool_location", ["locate_ffmpeg_tools", "recheck_tools"], ["locate_ffmpeg_tools", "recheck_tools"]),
    ("optional_tools_discovery", ["detect_optional_tools"], ["detect_optional_tools"]),
    ("resource_catalog", ["get_resource_catalog"], ["get_resource_catalog"]),
    ("product_aware_updater", ["UpdateTargetProduct::Tauri"], ["UpdateTargetProduct::Gpui"]),
    # AI & intelligence settings + persisted UI filters
    ("llm_config", ["llm_get_config", "llm_save_config"], ["llm_get_config", "llm_save_config"]),
    ("vision_engine", ["vision_set_engine_mode"], ["vision_set_engine_mode"]),
    ("face_engine", ["faces_set_engine_mode", "faces_purge_all_biometrics"], ["faces_set_engine_mode", "faces_purge_all_biometrics"]),
    ("ocr_review_queue", ["ocr_list_detections"], ["ocr_list_detections"]),
    ("persisted_ui_filters", ["save_ui_filters", "get_ui_filters"], ["save_ui_filters", "get_ui_filters"]),
]


def read_tree(directory: Path, exts: tuple[str, ...]) -> str:
    chunks = []
    for path in directory.rglob("*"):
        if path.is_file() and path.suffix in exts:
            chunks.append(path.read_text(encoding="utf-8", errors="ignore"))
    return "\n".join(chunks)


def main() -> int:
    tauri_rs_corpus = read_tree(TAURI_RS, (".rs",))
    tauri_corpus = read_tree(TAURI_UI, (".ts", ".svelte")) + "\n" + tauri_rs_corpus
    gpui_corpus = read_tree(GPUI_SRC, (".rs",))

    # Guard against re-introducing crate-wide dead_code suppression in GPUI
    gpui_main = (GPUI_SRC / "main.rs").read_text(encoding="utf-8", errors="ignore")
    failures = []
    if "#![allow(dead_code)]" in gpui_main:
        failures.append("crates/media-shack-gpui/src/main.rs must not re-enable #![allow(dead_code)]")

    for cap, tauri_pats, gpui_pats in SHARED_CAPABILITIES:
        for pat in tauri_pats:
            if pat not in tauri_corpus:
                failures.append(f"[{cap}] missing in Tauri: {pat}")
        for pat in gpui_pats:
            if pat not in gpui_corpus:
                failures.append(f"[{cap}] missing in GPUI: {pat}")

    if failures:
        print("UI/Core parity guard FAILED:", file=sys.stderr)
        for f in failures:
            print(f"  - {f}", file=sys.stderr)
        return 1

    print(f"UI/Core parity guard OK ({len(SHARED_CAPABILITIES)} shared capabilities verified).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

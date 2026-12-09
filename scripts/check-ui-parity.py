#!/usr/bin/env python3
"""Lightweight machine-checked parity guard between Tauri (ui/src/ + src-tauri/src/) and GPUI (crates/media-shack-gpui/src/).

Checks that key shared core workflows are wired in Tauri UI (ui/src/) and GPUI (crates/media-shack-gpui/src/)
separately from Rust backend wiring (src-tauri/src/) so unwired backend commands are caught.
Also verifies unified comparison/preview modes and the canonical shared Command Palette catalog.
Intended to run in CI and pre-commit hooks.
"""

from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
TAURI_UI = ROOT / "ui" / "src"
TAURI_RS = ROOT / "src-tauri" / "src"
GPUI_SRC = ROOT / "crates" / "media-shack-gpui" / "src"

# Backend-only Rust capabilities checked against src-tauri/src/ vs crates/media-shack-gpui/src/.
# (Includes capabilities whose Tauri UI wiring is owned by parallel agents and deferred until merge.)
TAURI_BACKEND_CAPABILITIES = [
    ("app_service_facade", ["AppService::new"], ["AppService::new"]),
    ("product_aware_updater", ["UpdateTargetProduct::Tauri"], ["UpdateTargetProduct::Gpui"]),
    ("close_confirmation_backend", ["stop_for_quit"], ["stop_for_quit"]),
    ("cache_management", ["get_cache_overview", "save_cache_preferences", "clear_cache_category"], ["get_cache_overview", "save_cache_preferences", "clear_cache_category"]),
    ("optional_tools_discovery", ["detect_optional_tools"], ["detect_optional_tools"]),
]

# Shared UI capabilities checked strictly against ui/src/ vs crates/media-shack-gpui/src/.
SHARED_CAPABILITIES = [
    # Queue lifecycle, scheduling, retry, and suspend/resume
    ("start_queue", ["start_queue"], ["start_queue"]),
    ("enqueue_dequeue_jobs", ["enqueue_jobs", "dequeue_jobs"], ["enqueue_jobs", "dequeue_jobs_with_cleanup"]),
    ("retry_jobs", ["retry_jobs", "retry_jobs_tolerant", "retry_job_with_preset"], ["retry_jobs", "retry_jobs_tolerant", "retry_job_with_preset"]),
    ("suspend_resume_encode", ["suspend_job_encode", "resume_job_encode", "stop_all_queue_jobs"], ["suspend_job_encode", "resume_job_encode", "stop_all_queue_jobs"]),
    ("queue_concurrency_and_recovery", ["set_parallel_encode_limit", "set_queue_recovery_settings"], ["set_parallel_encode_limit", "set_queue_recovery_settings"]),
    ("queue_preflight_and_drive_status", ["check_queue_preflight", "check_tab_drive_status"], ["check_queue_preflight", "check_tab_drive_status"]),
    # Staged publish, file ops, cleanup, and preview/comparison
    ("staged_publish_resolution", ["resolve_staged_publish", "get_staged_output_info", "reveal_staged_file"], ["resolve_staged_publish", "get_staged_output_info", "reveal_staged_file"]),
    ("source_file_management", ["rename_job_source", "delete_job_sources", "delete_job_outputs"], ["rename_job_source", "delete_job_sources", "delete_job_outputs"]),
    ("cleanup_and_replace_original", ["get_cleanup_candidates", "replace_original_with_completed_output"], ["get_cleanup_candidates", "replace_original_with_completed_output"]),
    ("sample_and_comparison", ["request_sample_preview", "get_job_comparison_availability"], ["request_sample_preview", "get_job_comparison_availability"]),
    ("unified_comparison_modes", ["heatmap", "Heatmap", "wipe", "Wipe", "Side-by-Side", "zoom-100"], ["Heatmap", "Wipe", "SideBySide", "Side-by-Side", "zoom_100"]),
    ("close_confirmation", ["check_close_status"], ["check_close_status"]),
    # Organize, tagging, faces, trash plan, repair report, catalog transcode
    ("tab_organize_and_decisions", ["tab_get_organize_overview", "set_job_decision"], ["tab_get_organize_overview", "set_job_decision"]),
    ("tab_tagging_and_suggestions", ["tab_tag_resources", "tab_untag_resource", "tab_suggest_tags"], ["tab_tag_resources", "tab_untag_resource", "tab_suggest_tags"]),
    ("tab_face_grouping", ["tab_run_face_grouping", "tab_label_face_and_tag"], ["tab_run_face_grouping", "tab_label_face_and_tag"]),
    ("tab_move_by_tag", ["tab_move_by_tag"], ["tab_move_by_tag"]),
    ("tab_trash_plan", ["preview_tab_trash", "execute_tab_trash_plan"], ["preview_tab_trash", "execute_tab_trash_plan"]),
    ("export_tab_repair_report", ["export_tab_repair_report"], ["export_tab_repair_report"]),
    ("transcode_from_catalog", ["transcode_enqueue_from_catalog"], ["transcode_enqueue_from_catalog"]),
    # Background tasks, tools, resources
    ("background_task_center", ["tasks_get_policy", "tasks_save_policy", "tasks_list", "tasks_stop_category"], ["tasks_get_policy", "tasks_save_policy", "tasks_list", "tasks_stop_category"]),
    ("ffmpeg_tool_location", ["locate_ffmpeg_tools", "recheck_tools"], ["locate_ffmpeg_tools", "recheck_tools"]),
    ("resource_catalog", ["get_resource_catalog"], ["get_resource_catalog"]),
    # AI & intelligence settings + persisted UI filters
    ("llm_config", ["llm_get_config", "llm_save_config"], ["llm_get_config", "llm_save_config"]),
    ("vision_engine", ["vision_set_engine_mode"], ["vision_set_engine_mode"]),
    ("face_engine", ["faces_set_engine_mode", "faces_purge_all_biometrics"], ["faces_set_engine_mode", "faces_purge_all_biometrics"]),
    ("ocr_review_queue", ["ocr_list_detections"], ["ocr_list_detections"]),
    ("persisted_ui_filters", ["save_ui_filters", "get_ui_filters"], ["save_ui_filters", "get_ui_filters"]),
    ("edit_video_ops", ["edit_analyze_merge", "edit_run_merge", "edit_run_rotate", "edit_cancel_op"], ["edit_analyze_merge", "edit_run_merge", "edit_run_rotate", "edit_cancel_op"]),
]

CANONICAL_PALETTE_IDS = [
    "theme-high-contrast",
    "theme-dark",
    "theme-light",
    "theme-auto",
    "new-tab",
    "open-settings",
    "mode-explore",
    "mode-encode",
    "mode-edit",
    "mode-organize",
    "mode-repair",
    "add-files",
    "add-folder",
    "toggle-filters",
    "toggle-inspector",
    "toggle-stats",
    "toggle-queue",
    "clear-selection",
    "configure-ffmpeg",
    "reload-ffprobe-tab",
    "backup-catalog",
    "check-updates",
]


def read_tree(directory: Path, exts: tuple[str, ...]) -> str:
    chunks = []
    for path in directory.rglob("*"):
        if path.is_file() and path.suffix in exts:
            chunks.append(path.read_text(encoding="utf-8", errors="ignore"))
    return "\n".join(chunks)


NATIVE_DIALOG_RE = re.compile(
    r"(?<![.\w$])(?:(?:window|globalThis|self)\s*\.\s*)?(alert|prompt|confirm)\s*\("
)


def strip_comments(source: str) -> str:
    # Remove HTML and block comments, plus full-line or whitespace-prefixed // comments.
    text = re.sub(r"<!--.*?-->", "", source, flags=re.DOTALL)
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.DOTALL)
    text = re.sub(r"(^|\s)//[^\n]*", r"\1", text, flags=re.MULTILINE)
    return text


def check_no_native_dialogs(failures: list[str]) -> int:
    checked = 0
    for path in sorted(TAURI_UI.rglob("*")):
        if not path.is_file() or path.suffix not in (".ts", ".svelte"):
            continue
        checked += 1
        cleaned = strip_comments(path.read_text(encoding="utf-8", errors="ignore"))
        for lineno, line in enumerate(cleaned.splitlines(), start=1):
            for match in NATIVE_DIALOG_RE.finditer(line):
                fn_name = match.group(1)
                rel = path.relative_to(ROOT)
                failures.append(
                    f"[no_native_dialogs] blocking native {fn_name}() call in {rel}:{lineno}"
                )
    return 1 if checked else 0


def check_no_dead_components(failures: list[str]) -> int:
    components_dir = TAURI_UI / "components"
    if not components_dir.is_dir():
        return 0
    component_files = sorted(
        p for p in components_dir.iterdir()
        if p.is_file() and p.suffix in (".svelte", ".ts")
    )
    all_ui_files = [
        (p, p.read_text(encoding="utf-8", errors="ignore"))
        for p in sorted(TAURI_UI.rglob("*"))
        if p.is_file() and p.suffix in (".ts", ".svelte")
    ]
    import_re_cache: dict[Path, re.Pattern[str]] = {}
    for comp in component_files:
        # Match imports referencing either full filename (e.g. Foo.svelte / bar.svelte.ts)
        # or extensionless TS stem (e.g. bar.svelte for bar.svelte.ts, or foo for foo.ts).
        names = {comp.name}
        if comp.suffix == ".ts":
            names.add(comp.stem)
        escaped = "|".join(re.escape(n) for n in sorted(names))
        import_re_cache[comp] = re.compile(
            rf"(?:import|export)\b[^\n;]*?['\"][^'\"]*(?:/|\.\.?/)(?:{escaped})['\"]"
        )

    for comp in component_files:
        pat = import_re_cache[comp]
        imported = any(
            pat.search(content)
            for other_path, content in all_ui_files
            if other_path != comp
        )
        if not imported:
            rel = comp.relative_to(ROOT)
            failures.append(f"[no_dead_components] component has zero imports in ui/src: {rel}")
    return len(component_files)


def main() -> int:
    tauri_rs_corpus = read_tree(TAURI_RS, (".rs",))
    tauri_ui_corpus = read_tree(TAURI_UI, (".ts", ".svelte"))
    gpui_corpus = read_tree(GPUI_SRC, (".rs",))

    # Guard against re-introducing crate-wide dead_code suppression in GPUI
    gpui_main = (GPUI_SRC / "main.rs").read_text(encoding="utf-8", errors="ignore")
    failures = []
    if "#![allow(dead_code)]" in gpui_main:
        failures.append("crates/media-shack-gpui/src/main.rs must not re-enable #![allow(dead_code)]")

    for cap, tauri_pats, gpui_pats in TAURI_BACKEND_CAPABILITIES:
        for pat in tauri_pats:
            if pat not in tauri_rs_corpus:
                failures.append(f"[{cap}] missing in Tauri backend (src-tauri/src): {pat}")
        for pat in gpui_pats:
            if pat not in gpui_corpus:
                failures.append(f"[{cap}] missing in GPUI: {pat}")

    for cap, tauri_pats, gpui_pats in SHARED_CAPABILITIES:
        for pat in tauri_pats:
            if pat not in tauri_ui_corpus:
                failures.append(f"[{cap}] missing in Tauri UI (ui/src): {pat}")
        for pat in gpui_pats:
            if pat not in gpui_corpus:
                failures.append(f"[{cap}] missing in GPUI: {pat}")

    tauri_palette = (TAURI_UI / "chrome" / "CommandPalette.svelte").read_text(encoding="utf-8", errors="ignore")
    gpui_palette = (GPUI_SRC / "ui" / "palette" / "command_palette.rs").read_text(encoding="utf-8", errors="ignore")
    for cmd_id in CANONICAL_PALETTE_IDS:
        if f"'{cmd_id}'" not in tauri_palette and f'"{cmd_id}"' not in tauri_palette:
            failures.append(f"[command_palette] missing canonical ID in CommandPalette.svelte: {cmd_id}")
        if f'"{cmd_id}"' not in gpui_palette:
            failures.append(f"[command_palette] missing canonical ID in command_palette.rs: {cmd_id}")

    dialog_checks = check_no_native_dialogs(failures)
    component_checks = check_no_dead_components(failures)

    if failures:
        print("UI/Core parity guard FAILED:", file=sys.stderr)
        for f in failures:
            print(f"  - {f}", file=sys.stderr)
        return 1

    total = (
        len(TAURI_BACKEND_CAPABILITIES)
        + len(SHARED_CAPABILITIES)
        + len(CANONICAL_PALETTE_IDS)
        + dialog_checks
        + component_checks
    )
    print(f"UI/Core parity guard OK ({total} checks verified across ui/src, src-tauri/src, and GPUI).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

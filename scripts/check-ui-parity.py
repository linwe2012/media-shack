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
SHARED_CAPABILITIES = [
    ("start_queue", ["start_queue"], ["start_queue_in_scheduler", "start_queue"]),
    ("close_confirmation", ["check_close_status", "stop_and_quit"], ["check_close_status", "stop_all_queues_for_quit"]),
    ("cache_management", ["get_cache_overview", "save_cache_preferences", "clear_cache_category"], ["get_cache_overview", "save_cache_preferences", "clear_cache_category"]),
    ("optional_tools_discovery", ["discover_optional_tools"], ["discover_optional_tools"]),
    ("product_aware_updater", ["UpdateTargetProduct::Tauri"], ["UpdateTargetProduct::Gpui"]),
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
    tauri_corpus = read_tree(TAURI_UI, (".ts", ".svelte")) + "\n" + read_tree(TAURI_RS, (".rs",))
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

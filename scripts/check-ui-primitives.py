#!/usr/bin/env python3
"""Ratcheting UI primitives guard for Media Shack (Tauri + GPUI).

Prevents regressions where raw HTML controls (<button>, <input>, <select>) or
hand-rolled GPUI controls are added outside the dedicated primitives folders
(`ui/src/components/`, `ui/src/primitives/`, `crates/media-shack-gpui/src/ui/components/`).

Usage:
  python3 scripts/check-ui-primitives.py                  # fail if any count exceeds baseline
  python3 scripts/check-ui-primitives.py --update-baseline # record current (lower) counts
"""

from __future__ import annotations

import glob
import json
import os
import re
import sys

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BASELINE_PATH = os.path.join(REPO_ROOT, "scripts", "ui-primitives-baseline.json")


def scan_metrics() -> dict[str, int]:
    tauri_raw_button = 0
    tauri_raw_checkbox = 0
    tauri_raw_range = 0
    tauri_raw_select = 0
    tauri_raw_text_input = 0

    svelte_files = sorted(
        glob.glob(os.path.join(REPO_ROOT, "ui", "src", "**", "*.svelte"), recursive=True)
    )
    for path in svelte_files:
        norm = path.replace("\\", "/")
        if "/ui/src/components/" in norm or "/ui/src/primitives/" in norm:
            continue
        with open(path, encoding="utf-8") as fh:
            txt = fh.read()
        # Strip <style> blocks so CSS attribute selectors like input[type='range'] are not counted.
        txt_no_style = re.sub(r"<style\b[^>]*>.*?</style>", "", txt, flags=re.DOTALL)
        tauri_raw_button += len(re.findall(r"<button\b", txt_no_style))
        tauri_raw_checkbox += len(re.findall(r'type=["\']checkbox["\']', txt_no_style))
        tauri_raw_range += len(re.findall(r'type=["\']range["\']', txt_no_style))
        tauri_raw_select += len(re.findall(r"<select\b", txt_no_style))
        tauri_raw_text_input += len(
            re.findall(
                r'<input\b(?![^>]*type=["\'](?:checkbox|range|hidden|file|radio)["\'])',
                txt_no_style,
            )
        )

    gpui_custom_seg_helper = 0
    gpui_raw_toggle_rows = 0
    gpui_modal_btn = 0
    gpui_on_click_divs = 0

    rs_files = sorted(
        glob.glob(
            os.path.join(REPO_ROOT, "crates", "media-shack-gpui", "src", "ui", "**", "*.rs"),
            recursive=True,
        )
    )
    for path in rs_files:
        norm = path.replace("\\", "/")
        if "/ui/components/" in norm or norm.endswith("/ui/slider.rs"):
            continue
        with open(path, encoding="utf-8") as fh:
            lines = fh.readlines()
        txt = "".join(lines)
        gpui_custom_seg_helper += len(re.findall(r"\bfn\s+seg_(?:btn|bar)\b", txt))
        gpui_modal_btn += len(re.findall(r"\bmodal_btn\s*\(", txt))
        gpui_on_click_divs += len(re.findall(r"\.on_click\s*\(", txt))
        # Count direct render_toggle_pill calls not paired with switch_row within the preceding 45 lines.
        for idx, line in enumerate(lines):
            if "render_toggle_pill(" in line and not line.strip().startswith("use "):
                window = "".join(lines[max(0, idx - 45) : idx])
                if "switch_row(" not in window:
                    gpui_raw_toggle_rows += 1

    return {
        "tauri_raw_button": tauri_raw_button,
        "tauri_raw_checkbox": tauri_raw_checkbox,
        "tauri_raw_range": tauri_raw_range,
        "tauri_raw_select": tauri_raw_select,
        "tauri_raw_text_input": tauri_raw_text_input,
        "gpui_custom_seg_helper": gpui_custom_seg_helper,
        "gpui_raw_toggle_rows": gpui_raw_toggle_rows,
        "gpui_modal_btn": gpui_modal_btn,
        "gpui_on_click_divs": gpui_on_click_divs,
    }


def main() -> int:
    metrics = scan_metrics()
    if "--update-baseline" in sys.argv:
        with open(BASELINE_PATH, "w", encoding="utf-8") as fh:
            json.dump(metrics, fh, indent=2, sort_keys=True)
            fh.write("\n")
        print(f"Updated UI primitives baseline at {os.path.relpath(BASELINE_PATH, REPO_ROOT)}:")
        for k, v in sorted(metrics.items()):
            print(f"  {k}: {v}")
        return 0

    if not os.path.exists(BASELINE_PATH):
        print(
            f"Missing baseline {os.path.relpath(BASELINE_PATH, REPO_ROOT)}. "
            "Run with --update-baseline to initialize.",
            file=sys.stderr,
        )
        return 1

    with open(BASELINE_PATH, encoding="utf-8") as fh:
        baseline: dict[str, int] = json.load(fh)

    regressions: list[str] = []
    improvements: list[str] = []
    for k, cur in sorted(metrics.items()):
        prev = baseline.get(k, 0)
        if cur > prev:
            regressions.append(f"  {k}: {cur} > baseline {prev} (+{cur - prev})")
        elif cur < prev:
            improvements.append(f"  {k}: {cur} < baseline {prev} (-{prev - cur})")

    if regressions:
        print("UI primitives guard FAILED (new raw controls introduced outside primitives/):", file=sys.stderr)
        for line in regressions:
            print(line, file=sys.stderr)
        print("Use ui/src/primitives or crates/media-shack-gpui/src/ui/components instead.", file=sys.stderr)
        return 1

    print("UI primitives guard OK (no regressions against baseline).")
    if improvements:
        print("Improvements detected (run --update-baseline to lock in lower counts):")
        for line in improvements:
            print(line)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

#!/usr/bin/env python3
"""CI status watcher and TOML release-gate coordinator for scripts/dev-executor.sh.

Maintains `.dev-executor/ci-status.json` by polling GitHub Actions (`build.yml`)
and coordinates `.dev-executor/releases/<id>.toml` manifests:
  - parse-release-toml    : validate & parse a release .toml manifest into JSON + release.sh argv
  - release-argv          : emit NUL-delimited argv tokens for scripts/release.sh
  - evaluate-release      : decide dispatch / defer / assign_fix / invalid for a .toml manifest
  - find-expedite-release : detect queued fix_ci / expedite .toml releases to preempt active builds
  - cancel-active         : cancel in-progress GitHub Actions build.yml runs before an expedited push
  - can-preempt-local     : detect when remote CI for the currently-building release already finished
                            and newer .toml releases are waiting in .dev-executor/releases/
"""

import argparse
import json
import os
import re
import subprocess
import sys
import time
import tomllib
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

DEFAULT_CLAIM_TTL_SEC = 2700  # 45 minutes
PUSH_GRACE_SEC = 180          # 3 minutes for GitHub Actions to register a newly pushed tag
GH_TIMEOUT_SEC = 15
FAILURE_LOG_MAX_LINES = 60
FAILURE_LOG_MAX_BYTES = 4096

IN_PROGRESS_STATUSES = {"queued", "in_progress", "waiting", "requested", "pending"}
FAILED_CONCLUSIONS = {"failure", "timed_out"}

BOOL_FIELDS = (
    "fix_ci",
    "expedite",
    "now",
    "no_compact",
    "relaunch",
    "install_dev_apps",
    "local_only",
)


def atomic_write_json(path: Path, data: Dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + f".tmp.{os.getpid()}")
    tmp.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def read_json(path: Path) -> Dict[str, Any]:
    if not path.exists():
        return {}
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except Exception:
        return {}


def sanitize_id(raw: str, fallback: str = "") -> str:
    clean = re.sub(r"[^A-Za-z0-9._-]", "_", raw).strip("_")
    if not clean:
        clean = re.sub(r"[^A-Za-z0-9._-]", "_", fallback).strip("_")
    if not clean:
        clean = f"rel-{int(time.time())}"
    return clean


def parse_release_toml(path: Path) -> Tuple[Optional[Dict[str, Any]], Optional[str]]:
    """Parse and validate a .dev-executor/releases/<id>.toml manifest."""
    fallback_id = sanitize_id(path.stem)
    try:
        raw_bytes = path.read_bytes()
    except Exception as exc:
        return None, f"Failed to read release TOML '{path.name}': {exc}"

    try:
        data = tomllib.loads(raw_bytes.decode("utf-8"))
    except Exception as exc:
        return None, f"Invalid TOML syntax in '{path.name}': {exc}"

    if not isinstance(data, dict):
        return None, f"Release TOML '{path.name}' must be a TOML table."

    raw_id = data.get("id", "")
    if raw_id is not None and not isinstance(raw_id, str):
        return None, "Field 'id' must be a string."
    req_id = sanitize_id(raw_id.strip() if isinstance(raw_id, str) else "", fallback_id)

    raw_summary = data.get("summary", "")
    if raw_summary is not None and not isinstance(raw_summary, str):
        return None, "Field 'summary' must be a string."
    summary = raw_summary.strip() if isinstance(raw_summary, str) else ""

    raw_model = data.get("model", "")
    if raw_model is not None and not isinstance(raw_model, str):
        return None, "Field 'model' must be a string."
    model = raw_model.strip() if isinstance(raw_model, str) else ""

    raw_version = data.get("version", "")
    if raw_version is not None and not isinstance(raw_version, str):
        return None, "Field 'version' must be a string."
    version = raw_version.strip().lstrip("v") if isinstance(raw_version, str) else ""

    raw_files = data.get("files", [])
    if raw_files is None:
        raw_files = []
    if not isinstance(raw_files, list) or not all(isinstance(f, str) for f in raw_files):
        return None, "Field 'files' must be an array of file path strings."
    files: List[str] = []
    seen_files = set()
    for f in raw_files:
        f_clean = f.strip()
        if f_clean and f_clean not in seen_files:
            seen_files.add(f_clean)
            files.append(f_clean)

    flags: Dict[str, bool] = {}
    for field in BOOL_FIELDS:
        val = data.get(field, False)
        if not isinstance(val, bool):
            return None, f"Field '{field}' must be a boolean (true/false)."
        flags[field] = val

    if flags["fix_ci"]:
        flags["expedite"] = True
        flags["no_compact"] = True
    elif flags["expedite"]:
        flags["no_compact"] = True

    if not flags["local_only"] and not summary:
        return None, "Missing required non-empty 'summary' field in release TOML (required unless local_only = true)."

    parsed: Dict[str, Any] = {
        "req_id": req_id,
        "summary": summary,
        "model": model,
        "version": version,
        "files": files,
        **flags,
    }
    return parsed, None


def build_release_argv(parsed: Dict[str, Any]) -> List[str]:
    """Convert a parsed release TOML dict into scripts/release.sh CLI flags."""
    argv: List[str] = []
    if parsed.get("model"):
        argv.extend(["--model", parsed["model"]])
    if parsed.get("local_only"):
        argv.append("--local")
    if parsed.get("fix_ci"):
        argv.append("--fix-ci")
    elif parsed.get("expedite"):
        argv.extend(["--expedite", "--no-compact"])
    if parsed.get("now"):
        argv.append("--now")
    if parsed.get("no_compact") and "--no-compact" not in argv and "--fix-ci" not in argv:
        argv.append("--no-compact")
    if parsed.get("relaunch"):
        argv.append("--relaunch")
    if parsed.get("install_dev_apps"):
        argv.append("--install-dev-apps")
    if parsed.get("version"):
        argv.append(parsed["version"])
    if parsed.get("summary"):
        argv.extend(["-m", parsed["summary"]])
    files = parsed.get("files") or []
    if files:
        argv.append("--files")
        argv.extend(files)
    return argv


def run_gh(args: List[str], cwd: Path) -> Tuple[int, str, str]:
    try:
        proc = subprocess.run(
            ["gh", *args],
            cwd=str(cwd),
            capture_output=True,
            text=True,
            timeout=GH_TIMEOUT_SEC,
        )
        return proc.returncode, proc.stdout, proc.stderr
    except Exception as exc:
        return 1, "", str(exc)


def fetch_failure_summary(run_id: int, cwd: Path) -> str:
    lines: List[str] = []
    rc, out, _ = run_gh(["run", "view", str(run_id), "--json", "jobs"], cwd)
    if rc == 0 and out.strip():
        try:
            data = json.loads(out)
            failed_jobs = [
                j.get("name", "unknown")
                for j in data.get("jobs", [])
                if j.get("conclusion") in ("failure", "timed_out", "cancelled")
            ]
            if failed_jobs:
                lines.append("Failing job(s): " + ", ".join(failed_jobs))
        except Exception:
            pass

    rc2, log_out, _ = run_gh(["run", "view", str(run_id), "--log-failed"], cwd)
    if rc2 == 0 and log_out.strip():
        tail_lines = log_out.strip().splitlines()[-FAILURE_LOG_MAX_LINES:]
        snippet = "\n".join(tail_lines)
        if len(snippet.encode("utf-8")) > FAILURE_LOG_MAX_BYTES:
            snippet = snippet.encode("utf-8")[-FAILURE_LOG_MAX_BYTES:].decode("utf-8", errors="ignore")
        lines.append("--- Failed log tail ---")
        lines.append(snippet)
    return "\n".join(lines).strip()


def normalize_claim(state: Dict[str, Any], now: int) -> None:
    """Clear expired claims in-place."""
    claim_state = state.get("claim_state") or "unclaimed"
    expires_at = int(state.get("claim_expires_at") or 0)
    if claim_state in ("claimed", "fixing") and expires_at > 0 and now >= expires_at:
        state["claim_state"] = "unclaimed"
        state["claimed_by"] = ""
        state["claimed_at"] = 0
        state["claim_expires_at"] = 0
        state["claim_run_id"] = 0


def cmd_poll(args: argparse.Namespace) -> int:
    state_dir = Path(args.state_dir)
    repo_root = Path(args.repo_root)
    status_path = state_dir / "ci-status.json"
    pushed_path = state_dir / "last-pushed-release.json"
    now = int(time.time())

    prev = read_json(status_path)
    pushed = read_json(pushed_path)

    rc, out, err = run_gh(
        [
            "run",
            "list",
            "--workflow",
            "build.yml",
            "--limit",
            "10",
            "--json",
            "databaseId,status,conclusion,headBranch,headSha,event,url,createdAt,updatedAt",
        ],
        repo_root,
    )

    if rc != 0:
        next_state = dict(prev)
        next_state["status"] = "unknown"
        next_state["polled_at"] = now
        next_state["poll_error"] = (err or "gh run list failed").strip()[:300]
        normalize_claim(next_state, now)
        atomic_write_json(status_path, next_state)
        print("unknown")
        return 0

    try:
        runs = json.loads(out) if out.strip() else []
    except Exception:
        runs = []

    tag_runs = [
        r for r in runs
        if r.get("event") == "push" and str(r.get("headBranch") or "").startswith("v")
    ]
    relevant_runs = tag_runs if tag_runs else [r for r in runs if r.get("event") == "push"]

    latest = relevant_runs[0] if relevant_runs else None
    active = next(
        (r for r in relevant_runs if str(r.get("status") or "").lower() in IN_PROGRESS_STATUSES),
        None,
    )

    pushed_tag = str(pushed.get("tag") or "")
    pushed_sha = str(pushed.get("commit") or "")
    pushed_at = int(pushed.get("pushed_at") or 0)
    pushed_local_failed = bool(pushed.get("local_failed", False))
    pushed_is_fix = bool(pushed.get("is_fix_ci", False))
    pushed_seen = False
    if pushed_tag or pushed_sha:
        for r in relevant_runs:
            if (pushed_sha and r.get("headSha") == pushed_sha) or (pushed_tag and r.get("headBranch") == pushed_tag):
                pushed_seen = True
                break

    pending_new_push = (
        bool(pushed_tag)
        and not pushed_local_failed
        and not pushed_seen
        and pushed_at > 0
        and (now - pushed_at) < PUSH_GRACE_SEC
    )

    next_state: Dict[str, Any] = {
        "status": "green",
        "polled_at": now,
        "poll_error": "",
        "latest_run_id": int(latest.get("databaseId") or 0) if latest else 0,
        "latest_tag": str(latest.get("headBranch") or "") if latest else "",
        "latest_sha": str(latest.get("headSha") or "") if latest else "",
        "latest_url": str(latest.get("url") or "") if latest else "",
        "latest_status": str(latest.get("status") or "") if latest else "",
        "latest_conclusion": str(latest.get("conclusion") or "") if latest else "",
        "active_run_id": int(active.get("databaseId") or 0) if active else 0,
        "active_tag": str(active.get("headBranch") or "") if active else (pushed_tag if pending_new_push else ""),
        "active_url": str(active.get("url") or "") if active else "",
        "claim_state": str(prev.get("claim_state") or "unclaimed"),
        "claimed_by": str(prev.get("claimed_by") or ""),
        "claimed_at": int(prev.get("claimed_at") or 0),
        "claim_expires_at": int(prev.get("claim_expires_at") or 0),
        "claim_run_id": int(prev.get("claim_run_id") or 0),
        "failed_run_id": int(prev.get("failed_run_id") or 0),
        "failed_tag": str(prev.get("failed_tag") or ""),
        "failed_url": str(prev.get("failed_url") or ""),
        "failure_summary": str(prev.get("failure_summary") or ""),
    }

    if active is not None or pending_new_push:
        next_state["status"] = "running"
        active_sha = str(active.get("headSha") or "") if active else pushed_sha
        active_branch = str(active.get("headBranch") or "") if active else pushed_tag
        if pushed_is_fix and ((pushed_sha and active_sha == pushed_sha) or (pushed_tag and active_branch == pushed_tag)):
            next_state["claim_state"] = "fixing"
    elif latest is not None:
        conclusion = str(latest.get("conclusion") or "").lower()
        latest_id = int(latest.get("databaseId") or 0)
        if conclusion in FAILED_CONCLUSIONS:
            next_state["status"] = "failed"
            next_state["failed_run_id"] = latest_id
            next_state["failed_tag"] = str(latest.get("headBranch") or "")
            next_state["failed_url"] = str(latest.get("url") or "")
            if int(prev.get("failed_run_id") or 0) != latest_id or not prev.get("failure_summary"):
                next_state["failure_summary"] = fetch_failure_summary(latest_id, repo_root)
            if int(prev.get("claim_run_id") or 0) != latest_id:
                next_state["claim_state"] = "unclaimed"
                next_state["claimed_by"] = ""
                next_state["claimed_at"] = 0
                next_state["claim_expires_at"] = 0
                next_state["claim_run_id"] = 0
        else:
            next_state["status"] = "green"
            next_state["claim_state"] = "unclaimed"
            next_state["claimed_by"] = ""
            next_state["claimed_at"] = 0
            next_state["claim_expires_at"] = 0
            next_state["claim_run_id"] = 0
            next_state["failed_run_id"] = 0
            next_state["failed_tag"] = ""
            next_state["failed_url"] = ""
            next_state["failure_summary"] = ""
    else:
        next_state["status"] = "green"

    normalize_claim(next_state, now)
    atomic_write_json(status_path, next_state)
    print(next_state["status"])
    return 0


def cmd_cancel_active(args: argparse.Namespace) -> int:
    """Cancel any in-progress remote GitHub Actions build.yml runs."""
    state_dir = Path(args.state_dir)
    repo_root = Path(args.repo_root)
    status_path = state_dir / "ci-status.json"

    rc, out, _ = run_gh(
        [
            "run",
            "list",
            "--workflow",
            "build.yml",
            "--limit",
            "10",
            "--json",
            "databaseId,status,headBranch",
        ],
        repo_root,
    )
    canceled: List[str] = []
    if rc == 0 and out.strip():
        try:
            runs = json.loads(out)
        except Exception:
            runs = []
        for r in runs:
            if str(r.get("status") or "").lower() in IN_PROGRESS_STATUSES:
                rid = str(r.get("databaseId") or "")
                if rid:
                    c_rc, _, _ = run_gh(["run", "cancel", rid], repo_root)
                    if c_rc == 0:
                        canceled.append(f"{rid}({r.get('headBranch') or ''})")

    state = read_json(status_path)
    if state:
        state["active_run_id"] = 0
        state["active_tag"] = ""
        state["active_url"] = ""
        if state.get("status") == "running":
            state["status"] = "green"
        atomic_write_json(status_path, state)

    print(" ".join(canceled))
    return 0


def cmd_can_preempt_local(args: argparse.Namespace) -> int:
    """Exit 0 if the currently-building local release already finished remote CI
    and there is at least one waiting non-local release manifest in releases_dir."""
    state_dir = Path(args.state_dir)
    releases_dir = Path(args.releases_dir)
    status_path = state_dir / "ci-status.json"
    pushed_path = state_dir / "last-pushed-release.json"

    pushed = read_json(pushed_path)
    state = read_json(status_path)
    pushed_tag = str(pushed.get("tag") or "")
    pushed_sha = str(pushed.get("commit") or "")
    if not pushed_tag and not pushed_sha:
        return 1
    if bool(pushed.get("local_failed", False)):
        return 1

    if str(state.get("status") or "") == "running":
        return 1
    latest_tag = str(state.get("latest_tag") or "")
    latest_sha = str(state.get("latest_sha") or "")
    latest_status = str(state.get("latest_status") or "").lower()
    if latest_status != "completed":
        return 1
    if not ((pushed_sha and latest_sha == pushed_sha) or (pushed_tag and latest_tag == pushed_tag)):
        return 1

    if not releases_dir.is_dir():
        return 1
    for p in sorted(releases_dir.glob("*.toml"), key=lambda x: x.stat().st_mtime):
        parsed, err = parse_release_toml(p)
        if err is None and parsed is not None and not parsed["local_only"]:
            print(pushed_tag or pushed_sha[:7])
            return 0
    return 1


def cmd_find_expedite_release(args: argparse.Namespace) -> int:
    """Print the oldest queued expedite / fix_ci release .toml path, or exit 1."""
    releases_dir = Path(args.releases_dir)
    if not releases_dir.is_dir():
        return 1
    for p in sorted(releases_dir.glob("*.toml"), key=lambda x: x.stat().st_mtime):
        parsed, err = parse_release_toml(p)
        if err is None and parsed is not None and not parsed["local_only"] and parsed["expedite"]:
            print(str(p))
            return 0
    return 1


def cmd_parse_release_toml(args: argparse.Namespace) -> int:
    path = Path(args.file)
    parsed, err = parse_release_toml(path)
    if err is not None or parsed is None:
        print(json.dumps({
            "ok": False,
            "req_id": sanitize_id(path.stem),
            "error": err or "Invalid release TOML.",
        }))
        return 1
    print(json.dumps({
        "ok": True,
        "release": parsed,
        "argv": build_release_argv(parsed),
    }))
    return 0


def cmd_release_argv(args: argparse.Namespace) -> int:
    path = Path(args.file)
    parsed, err = parse_release_toml(path)
    if err is not None or parsed is None:
        sys.stderr.write((err or "Invalid release TOML.") + "\n")
        return 1
    for tok in build_release_argv(parsed):
        sys.stdout.write(tok + "\0")
    return 0


def cmd_evaluate(args: argparse.Namespace) -> int:
    state_dir = Path(args.state_dir)
    status_path = state_dir / "ci-status.json"
    pushed_path = state_dir / "last-pushed-release.json"
    claim_ttl = int(args.claim_ttl or DEFAULT_CLAIM_TTL_SEC)
    now = int(time.time())

    path = Path(args.file)
    parsed, err = parse_release_toml(path)
    if err is not None or parsed is None:
        print(json.dumps({
            "action": "invalid",
            "req_id": sanitize_id(path.stem),
            "error": err or "Invalid release TOML.",
        }))
        return 0

    req_id = parsed["req_id"]
    summary = parsed["summary"]

    if parsed["local_only"]:
        print(json.dumps({
            "action": "dispatch",
            "req_id": req_id,
            "summary": summary,
            "expedite": False,
            "reason": "local_only",
        }))
        return 0

    state = read_json(status_path)
    pushed = read_json(pushed_path)
    normalize_claim(state, now)

    if parsed["fix_ci"] or parsed["expedite"]:
        if parsed["fix_ci"]:
            state["claim_state"] = "fixing"
            state["claimed_by"] = req_id
            state["claimed_at"] = now
            state["claim_expires_at"] = now + claim_ttl
            if state.get("failed_run_id"):
                state["claim_run_id"] = int(state["failed_run_id"])
            atomic_write_json(status_path, state)
        print(json.dumps({
            "action": "dispatch",
            "req_id": req_id,
            "summary": summary,
            "expedite": True,
            "reason": "fix_ci" if parsed["fix_ci"] else "expedite",
        }))
        return 0

    if parsed["now"]:
        print(json.dumps({
            "action": "dispatch",
            "req_id": req_id,
            "summary": summary,
            "expedite": False,
            "reason": "now_override",
        }))
        return 0

    pushed_tag = str(pushed.get("tag") or "")
    pushed_at = int(pushed.get("pushed_at") or 0)
    pushed_local_failed = bool(pushed.get("local_failed", False))
    polled_at = int(state.get("polled_at") or 0)
    if (
        pushed_tag
        and not pushed_local_failed
        and pushed_at > polled_at
        and (now - pushed_at) < PUSH_GRACE_SEC
    ):
        print(json.dumps({
            "action": "defer",
            "req_id": req_id,
            "summary": summary,
            "reason": "ci_running",
            "detail": f"Waiting for newly pushed release {pushed_tag} to finish remote CI.",
        }))
        return 0

    ci_status = str(state.get("status") or "unknown")

    if ci_status == "running":
        active_tag = state.get("active_tag") or "latest release"
        active_id = state.get("active_run_id") or ""
        detail = f"Remote CI is currently running for {active_tag}" + (f" (run {active_id})" if active_id else "") + "."
        print(json.dumps({
            "action": "defer",
            "req_id": req_id,
            "summary": summary,
            "reason": "ci_running",
            "detail": detail,
        }))
        return 0

    if ci_status == "failed":
        claim_state = str(state.get("claim_state") or "unclaimed")
        if claim_state in ("claimed", "fixing"):
            claimed_by = state.get("claimed_by") or "another agent"
            remaining_min = max(1, (int(state.get("claim_expires_at") or now) - now + 59) // 60)
            print(json.dumps({
                "action": "defer",
                "req_id": req_id,
                "summary": summary,
                "reason": "ci_fix_in_progress",
                "detail": f"CI failure is already claimed by {claimed_by} (~{remaining_min}m remaining on lease). Waiting silently until CI turns green.",
            }))
            return 0

        failed_run_id = int(state.get("failed_run_id") or 0)
        state["claim_state"] = "claimed"
        state["claimed_by"] = req_id
        state["claimed_at"] = now
        state["claim_expires_at"] = now + claim_ttl
        state["claim_run_id"] = failed_run_id
        atomic_write_json(status_path, state)

        print(json.dumps({
            "action": "assign_fix",
            "req_id": req_id,
            "summary": summary,
            "reason": "ci_failed_unclaimed",
            "run_id": failed_run_id,
            "tag": str(state.get("failed_tag") or ""),
            "url": str(state.get("failed_url") or ""),
            "claim_ttl_min": max(1, claim_ttl // 60),
            "failure_summary": str(state.get("failure_summary") or ""),
        }))
        return 0

    print(json.dumps({
        "action": "dispatch",
        "req_id": req_id,
        "summary": summary,
        "expedite": False,
        "reason": ci_status,
    }))
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="CI watcher & TOML release gate helper for dev-executor")
    sub = parser.add_subparsers(dest="subcmd", required=True)

    p_poll = sub.add_parser("poll")
    p_poll.add_argument("--state-dir", required=True)
    p_poll.add_argument("--repo-root", required=True)
    p_poll.add_argument("--claim-ttl", type=int, default=DEFAULT_CLAIM_TTL_SEC)
    p_poll.set_defaults(func=cmd_poll)

    p_parse = sub.add_parser("parse-release-toml")
    p_parse.add_argument("--file", required=True)
    p_parse.set_defaults(func=cmd_parse_release_toml)

    p_argv = sub.add_parser("release-argv")
    p_argv.add_argument("--file", required=True)
    p_argv.set_defaults(func=cmd_release_argv)

    p_eval = sub.add_parser("evaluate-release")
    p_eval.add_argument("--state-dir", required=True)
    p_eval.add_argument("--file", required=True)
    p_eval.add_argument("--claim-ttl", type=int, default=DEFAULT_CLAIM_TTL_SEC)
    p_eval.set_defaults(func=cmd_evaluate)

    p_cancel = sub.add_parser("cancel-active")
    p_cancel.add_argument("--state-dir", required=True)
    p_cancel.add_argument("--repo-root", required=True)
    p_cancel.set_defaults(func=cmd_cancel_active)

    p_preempt = sub.add_parser("can-preempt-local")
    p_preempt.add_argument("--state-dir", required=True)
    p_preempt.add_argument("--releases-dir", required=True)
    p_preempt.set_defaults(func=cmd_can_preempt_local)

    p_exp = sub.add_parser("find-expedite-release")
    p_exp.add_argument("--releases-dir", required=True)
    p_exp.set_defaults(func=cmd_find_expedite_release)

    args = parser.parse_args()
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())

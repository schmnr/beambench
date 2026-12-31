"""Choose CI jobs from the tested base and verify release evidence for HEAD."""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
JOBS = {
    "rust": "Rust (build, test, clippy)",
    "frontend": "Frontend (build, test, lint)",
    "macos-serial": "macOS serial initialization regression",
    "windows-source-tests": "Windows source tests",
    "windows-frontend": "Windows frontend tests",
    "windows-runtime": "Windows release runtime isolation",
}
FULL = set(JOBS) | {"machines", "full"}
DOCS = {"README.md", "AGENTS.md", "CONTRIBUTING.md", "CHANGELOG.md", "SECURITY.md",
        "SUPPORT.md", "CODE_OF_CONDUCT.md", "SOURCE.md", "TRADEMARKS.md"}
PLATFORM = re.compile(r"windows|win32|msvc|ch340|serial|usb|platform|remotehost", re.I)
# Match OS branches in the whole file, including unchanged guards around edited
# code. Rust's slice.windows(n) and translated strings are not platform tests.
WINDOWS = (r"cfg.*windows|::windows(::|_)|windows::|winapi|Win32|msvc|WebView2|"
           r"isWindows|win32|navigator[.]platform")


def select(paths, windows_files=()):
    """Union the checks for every file. Treat new categories conservatively."""
    jobs = set()
    for path in paths:
        if (path in DOCS or path.startswith((".github/ISSUE_TEMPLATE/", ".github/assets/"))
                or path.startswith("docs/") and path.endswith((".md", ".png", ".jpg"))):
            continue
        if path.endswith(("/Cargo.toml", "/Cargo.lock", "/build.rs")):
            return FULL
        if path.startswith("tauri-app/src/"):
            jobs.add("frontend")
            if path.startswith(("tauri-app/src/locales/", "tauri-app/src/assets/",
                                "tauri-app/src/icons/", "tauri-app/src/components/icons/")) or path.endswith(".css"):
                continue
            # The editor, stores and services can all change what gets sent.
            if path.endswith((".test.ts", ".test.tsx")):
                if PLATFORM.search(path) or path in windows_files:
                    jobs.add("windows-frontend")
                continue
            jobs.add("machines")
            if PLATFORM.search(path) or path in windows_files or path in {
                "tauri-app/src/main.tsx", "tauri-app/src/App.tsx",
                "tauri-app/src/services/invoke.ts", "tauri-app/src/services/updateService.ts",
            }:
                jobs.update(("windows-runtime", "windows-frontend"))
        elif path.startswith(("crates/beambench-", "tauri-app/src-tauri/src/")):
            # Frontend contract tests read Rust commands, presets and error codes.
            jobs.update(("rust", "machines", "frontend"))
            if path.startswith(("tauri-app/src-tauri/", "crates/beambench-cli/",
                                "crates/beambench-api/", "crates/beambench-buildinfo/",
                                "crates/beambench-camera/", "crates/beambench-galvo/")):
                jobs.update(("windows-source-tests", "windows-runtime"))
            if PLATFORM.search(path) or path.startswith("crates/beambench-discovery/") or path in windows_files:
                jobs.update(("windows-source-tests", "windows-runtime", "windows-frontend"))
            if re.search("serial|ch340|discovery", path, re.I):
                jobs.add("macos-serial")
        else:
            # Includes version files, dependencies, vendored code, packaging and CI.
            return FULL
    return jobs


def command(*args):
    return subprocess.check_output(args, cwd=ROOT).decode("utf-8", "surrogateescape")


def api(endpoint):
    repo = os.environ.get("GITHUB_REPOSITORY", "schmnr/beambench")
    return json.loads(command("gh", "api", f"repos/{repo}/actions/{endpoint}"))


def base_commit(event):
    if event == "pull_request":
        # Checkout is the synthetic merge commit, so compare directly to its base.
        return json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())["pull_request"]["base"]["sha"]
    if event == "push":
        # A cancelled or red push must not hide changes from the next push.
        runs = api("workflows/ci.yml/runs?branch=main&event=push&status=success&per_page=1")
        return next((r["head_sha"] for r in runs["workflow_runs"]), None)
    return None


def changed_jobs(base):
    if not base or not re.fullmatch("[0-9a-f]{40}", base):
        return FULL
    if subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"],
                      cwd=ROOT, stderr=subprocess.DEVNULL).returncode:
        return FULL
    # Include both sides of renames. Never split untrusted paths on whitespace.
    diff = ["git", "diff", "--no-renames", "--name-only", "-z", base, "HEAD"]
    paths = command(*diff, "--").split("\0")[:-1]
    if not paths:
        return FULL
    jobs = select(paths)
    if jobs == FULL or not any(p.endswith((".rs", ".ts", ".tsx")) for p in paths):
        return jobs
    code = ["crates/*.rs", "tauri-app/src/*.ts", "tauri-app/src/*.tsx", "tauri-app/src-tauri/*.rs"]
    result = subprocess.run(
        ["git", "grep", "-lzE", WINDOWS, base, "HEAD", "--", *code],
        cwd=ROOT, stdout=subprocess.PIPE,
    )
    if result.returncode not in (0, 1):  # git grep returns 1 for no matches.
        return FULL
    native_paths = {os.fsdecode(item.partition(b":")[2]) for item in result.stdout.split(b"\0")}
    # Shared controller modules also contain platform error fixtures. Only
    # changes to those messages should independently trigger Windows builds.
    native_paths.update(command(*diff, "-G", "Windows|SetCommState|CreateFileW|CH340",
                                "--", *code).split("\0"))
    return select(paths, native_paths)


def plan():
    try:
        jobs = changed_jobs(base_commit(os.environ["GITHUB_EVENT_NAME"]))
    except (OSError, KeyError, ValueError, subprocess.CalledProcessError):
        print("::warning::Unable to establish a tested base. Running full CI.")
        jobs = FULL
    print("Selected checks:", ", ".join(sorted(jobs)) or "documentation only")
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        print("checks=" + json.dumps(sorted(jobs)), file=output)


def verify_release():
    sha = command("git", "rev-parse", "HEAD").strip()
    response = api(f"workflows/ci.yml/runs?branch=main&head_sha={sha}&per_page=100")
    runs = [r for r in response["workflow_runs"] if r["head_sha"] == sha
            and r["head_branch"] == "main" and r["event"] in ("push", "workflow_dispatch")]
    latest = max(runs, key=lambda r: r["id"], default=None)
    if not latest or latest["status"] != "completed" or latest["conclusion"] != "success":
        sys.exit(f"Missing green CI for {sha}. Run the full CI workflow on main before releasing.")
    checks = api(f"runs/{latest['id']}/jobs?filter=latest&per_page=100")["jobs"]
    passed = {j["name"] for j in checks if j["conclusion"] == "success" and j["head_sha"] == sha}
    required = set(JOBS.values()) | {"Select checks", "Windows source regression", "Full release checks"}
    missing = required - passed
    if missing:
        sys.exit("Full CI required for this commit. Missing: " + ", ".join(sorted(missing)))
    print(f"Full CI passed for {sha}: {latest['html_url']}")


if __name__ == "__main__":
    if sys.argv[1:] == ["plan"]:
        plan()
    elif sys.argv[1:] == ["verify-release"]:
        verify_release()
    else:
        sys.exit("Usage: python3 scripts/ci.py plan|verify-release")

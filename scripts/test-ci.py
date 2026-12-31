"""Offline checks for CI selection and release gating."""

import contextlib
import io
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import ci


class SelectionTests(unittest.TestCase):
    def test_docs_and_ui(self):
        self.assertEqual(ci.select(["README.md", "docs/machines/example.md"]), set())
        for path in ["index.css", "locales/de.json", "theme.test.ts"]:
            self.assertEqual(ci.select(["tauri-app/src/" + path]), {"frontend"})
        test = "tauri-app/src/utils/platform.test.ts"
        self.assertEqual(ci.select([test], {test}), {"frontend", "windows-frontend"})
        self.assertEqual(ci.select(["tauri-app/src/components/machine/MovePanel.tsx"]),
                         {"frontend", "machines"})

    def test_machine_checks_cannot_be_diluted_by_other_paths(self):
        for path in ["crates/beambench-planner/src/lib.rs",
                     "crates/beambench-service/assets/laser-catalog.json",
                     "crates/beambench-grbl/src/lib.rs", "crates/beambench-streamer/src/lib.rs"]:
            self.assertTrue({"rust", "machines"} <= ci.select(["README.md", path, "CHANGELOG.md"]))

    def test_platform_regressions(self):
        serial = ci.select(["crates/beambench-serial/src/real.rs"])
        self.assertTrue({"macos-serial", "windows-source-tests", "windows-runtime", "machines"} <= serial)
        native = ci.select(["tauri-app/src-tauri/src/main.rs"])
        self.assertTrue({"rust", "windows-source-tests", "windows-runtime"} <= native)
        for path in ["main.tsx", "utils/platform.ts", "App.tsx"]:
            self.assertTrue({"windows-frontend", "windows-runtime"} <= ci.select(["tauri-app/src/" + path]))

    def test_manual_unrecognized_release_and_dependency_changes_run_everything(self):
        self.assertEqual(ci.changed_jobs(ci.base_commit("workflow_dispatch")), ci.FULL)
        for path in ["unexpected/file", ".github/workflows/ci.yml", "Cargo.lock", "Cargo.toml",
                     "vendor/serialport/src/lib.rs", "scripts/harden-linux-appimage",
                     "tauri-app/package.json", "tauri-app/package-lock.json",
                     "tauri-app/src-tauri/tauri.conf.json", "crates/beambench-service/Cargo.toml"]:
            self.assertEqual(ci.select([path]), ci.FULL, path)

    def test_pull_request_uses_its_own_base(self):
        with tempfile.TemporaryDirectory() as tmp:
            event = Path(tmp) / "event.json"
            event.write_text(json.dumps({"pull_request": {"base": {"sha": "b" * 40}}}))
            with patch.dict(os.environ, GITHUB_EVENT_PATH=str(event)):
                self.assertEqual(ci.base_commit("pull_request"), "b" * 40)

    def test_api_failure_runs_everything(self):
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / "output"
            with patch.dict(os.environ, GITHUB_OUTPUT=str(output), GITHUB_EVENT_NAME="push"), \
                    patch.object(ci, "api", side_effect=OSError), contextlib.redirect_stdout(io.StringIO()):
                ci.plan()
            self.assertEqual(set(json.loads(output.read_text().split("=", 1)[1])), ci.FULL)

    def test_push_includes_unverified_ancestors_and_both_sides_of_renames(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(ci, "ROOT", Path(tmp)):
            def git(*args):
                return ci.command("git", *args).strip()

            def commit():
                git("add", "-A")
                git("-c", "user.name=Test", "-c", "user.email=test@example.org",
                    "-c", "commit.gpgsign=false", "commit", "-qm", "fixture")
                return git("rev-parse", "HEAD")

            git("init", "-q")
            source = Path(tmp) / "crates/beambench-grbl/src/lib.rs"
            source.parent.mkdir(parents=True)
            source.write_text("fn fixture() {}")
            base = commit()
            source.rename(Path(tmp) / "README.md")
            intermediate = commit()
            (Path(tmp) / "CHANGELOG.md").write_text("documentation")
            commit()
            with patch.object(ci, "api", return_value={"workflow_runs": [{"head_sha": base}]}) as api:
                self.assertIn("machines", ci.changed_jobs(ci.base_commit("push")))
                self.assertIn("status=success", api.call_args.args[0])
            self.assertEqual(ci.changed_jobs(intermediate), set())
            self.assertEqual(ci.changed_jobs("f" * 40), ci.FULL)
            source.write_text("fn fixture() { items.windows(2); }")
            generic = commit()
            self.assertNotIn("windows-runtime", ci.changed_jobs(base))
            source.write_text("#[cfg(windows)]\nfn fixture() { first(); }")
            guarded = commit()
            self.assertIn("windows-runtime", ci.changed_jobs(generic))
            source.write_text("#[cfg(windows)]\nfn fixture() { second(); }")
            commit()
            self.assertIn("windows-runtime", ci.changed_jobs(guarded))
            source.write_text("fn fixture() {}")
            commit()
            self.assertIn("windows-runtime", ci.changed_jobs(guarded))


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        self.run_info = dict(head_sha="a" * 40, id=5, event="push", head_branch="main",
                             status="completed", conclusion="success", html_url="example")
        self.jobs = [dict(name=name, conclusion="success", head_sha="a" * 40) for name in
                     [*ci.JOBS.values(), "Select checks", "Windows source regression", "Full release checks"]]

    def verify(self, *runs):
        with patch.object(ci, "command", return_value="a" * 40), contextlib.redirect_stdout(io.StringIO()), \
                patch.object(ci, "api", side_effect=[{"workflow_runs": list(runs)}, {"jobs": self.jobs}]):
            ci.verify_release()

    def test_full_main_push_or_dispatch_passes(self):
        self.verify(self.run_info)
        self.verify(dict(self.run_info, event="workflow_dispatch"))

    def test_no_cross_commit_or_pr_credit(self):
        for values in [dict(head_sha="b" * 40), dict(event="pull_request"), dict(head_branch="feature")]:
            with self.assertRaises(SystemExit):
                self.verify(dict(self.run_info, **values))

    def test_old_success_cannot_cover_a_newer_failure(self):
        for result in ["failure", "cancelled", None]:
            with self.assertRaises(SystemExit):
                self.verify(self.run_info, dict(self.run_info, id=6, conclusion=result))

    def test_partial_green_or_missing_evidence_is_insufficient(self):
        for job in self.jobs:
            for values in [dict(conclusion="skipped"), dict(head_sha="b" * 40)]:
                with patch.dict(job, values), self.assertRaises(SystemExit):
                    self.verify(self.run_info)
        self.jobs.clear()
        with self.assertRaises(SystemExit):
            self.verify(self.run_info)


if __name__ == "__main__":
    unittest.main()

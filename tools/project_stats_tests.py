#!/usr/bin/env python3
"""Behaviour checks for source metrics, Git history and Rust test inventories."""
from __future__ import annotations

import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).resolve().parent / "project-stats.py"
SPEC = importlib.util.spec_from_file_location("aede_project_stats", SCRIPT)
stats = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(stats)


class ProjectFixture:
    def __init__(self, root):
        self.root = Path(root)
        self.write("Cargo.toml", '[workspace]\nmembers = ["crates/core", "crates/client"]\n')
        self.write("Cargo.lock", "# Dependency identities\n")
        self.write("crates/core/Cargo.toml", '[package]\nname = "aede-core"\nversion = "0.1.0"\n')
        self.write("crates/client/Cargo.toml", '[package]\nname = "aede-client"\nversion = "0.1.0"\n')

    def write(self, name, content):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
        return path

    def artifact(self, crate, source, kind, target, test=True):
        return {
            "reason": "compiler-artifact", "profile": {"test": test},
            "target": {"kind": [kind], "src_path": str(self.root / f"crates/{crate}/{source}"), "name": target},
            "executable": str(self.root / f"target/{target}"),
        }


class SourceMetricTests(unittest.TestCase):
    def test_javascript_module_extensions_are_counted_without_including_vendor_modules(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = ProjectFixture(directory)
            fixture.write("tools/build.mjs", "// Authored module\nexport const build = 1;\n")
            fixture.write("tools/check.cjs", "module.exports = 1;\n")
            fixture.write("tools/vendor/imported.mjs", "Third party\n" * 100)
            report = stats.collect(fixture.root)
            self.assertEqual({"files": 2, "physical_lines": 3, "nonblank_lines": 3}, report["source"]["by_language"]["JavaScript"])

    def test_authored_sources_are_counted_by_crate_and_category_without_generated_files(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = ProjectFixture(directory)
            fixture.write("crates/core/src/lib.rs", '// Explanation\n\n#[cfg(test)]\n#[path = "signals.rs"]\nmod signals;\npub fn run() {}\n')
            fixture.write("crates/core/src/signals.rs", "// Test-only mathematical signal\npub fn signal() {}\n")
            fixture.write("crates/core/src/lib_tests.rs", "#[test]\nfn works() {}\n")
            fixture.write("crates/core/tests/integration.rs", "// Integration source\n")
            fixture.write("crates/core/examples/demo.rs", "fn main() {}")
            fixture.write("crates/core/schema.sql", "CREATE TABLE item (id TEXT);\n")
            fixture.write("crates/client/src/main.rs", "fn main() {}\r\n\r\n")
            fixture.write("tools/check.sh", "#!/bin/sh\nexit 0\n")
            fixture.write("tools/check_tests.py", "def test_contract():\n    pass\n")
            fixture.write("site/app.js", "export const version = 1;\n")
            for name in ("target/generated.rs", "crates/core/target/generated.rs", "tools/vendor/imported.py", "site/dist/app.js", "site/node_modules/package/index.js", "site/.cache/app.js", "crates/core/generated/table.rs"):
                fixture.write(name, "Unrelated generated source\n" * 100)
            fixture.write("crates/core/tests/fixtures/data.json", '{"not": "code"}\n')
            fixture.write("docs/manual.md", "# Manual\n")
            fixture.write("docs/fr/manual.md", "# Manuel\n")
            fixture.write("docs/library.md", "# Library topic without a manifest entry\n")
            fixture.write("docs/fr/library.md", "# Bibliothèque\n")
            fixture.write("docs/site-manual.json", json.dumps([{"slug": "manual/start", "section": "manual", "source": {"en": "docs/manual.md", "fr": "docs/fr/manual.md"}}]))
            with patch.object(stats, "git_revision", return_value=None):
                report = stats.collect(fixture.root)
            self.assertIsNone(report["unit_tests"])
            self.assertEqual({"files": 10, "physical_lines": 20, "nonblank_lines": 18}, report["source"]["total"])
            rows = {row["name"]: row for row in report["source"]["crates"]}
            self.assertEqual(7, rows["aede-core"]["production"]["physical_lines"])
            self.assertEqual(5, rows["aede-core"]["tests"]["physical_lines"])
            self.assertEqual(1, rows["aede-core"]["examples"]["physical_lines"])
            self.assertEqual(2, rows["aede-client"]["production"]["physical_lines"])
            self.assertEqual({"markdown_files": 4, "published_pages_by_language": {"en": 2, "fr": 2}}, report["source"]["documentation"])

    def test_linked_sources_and_directories_are_not_counted(self):
        with tempfile.TemporaryDirectory() as directory, tempfile.TemporaryDirectory() as outside:
            fixture = ProjectFixture(directory)
            fixture.write("crates/core/src/lib.rs", "pub fn run() {}\n")
            fixture.write("site/app.js", "export const version = 1;\n")
            external = Path(outside) / "outside.rs"
            external.write_text("External source\n" * 100, encoding="utf-8")
            try:
                (fixture.root / "crates/core/src/link.rs").symlink_to(external)
                (fixture.root / "site/external").symlink_to(outside, target_is_directory=True)
            except (OSError, NotImplementedError) as error:
                self.skipTest(f"This environment cannot create symlinks: {error}")
            report = stats.collect(fixture.root)
            self.assertEqual(2, report["source"]["total"]["files"])
            self.assertEqual(2, report["source"]["total"]["physical_lines"])

    def test_unreadable_or_binary_named_source_is_reported_instead_of_silently_omitted(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = ProjectFixture(directory)
            path = fixture.write("tools/broken.py", "normal source")
            path.write_bytes(b"binary\0source")
            with self.assertRaisesRegex(stats.StatsError, "NUL"):
                stats.collect(fixture.root)
            path.write_bytes(b"\xff")
            with self.assertRaisesRegex(stats.StatsError, "UTF-8"):
                stats.collect(fixture.root)
            path.unlink()
            rust = fixture.write("crates/core/src/lib.rs", "source")
            rust.write_bytes(b"\xff")
            with self.assertRaisesRegex(stats.StatsError, "UTF-8"):
                stats.collect(fixture.root)


class GitHistoryTests(unittest.TestCase):
    def git(self, root, *arguments):
        # Identity and signing settings belong to each fixture command, never
        # the developer's global Git configuration. Cloning stays on local disk.
        result = subprocess.run([
            "git", "-c", "user.name=Aede statistics tests",
            "-c", "user.email=statistics@example.invalid",
            "-c", "commit.gpgsign=false", "-c", "protocol.file.allow=always",
            *arguments,
        ], cwd=root, capture_output=True, text=True, encoding="utf-8")
        self.assertEqual(0, result.returncode, result.stderr)
        return result.stdout.strip()

    def repository(self, root):
        self.git(root, "init", "--quiet", "--initial-branch=main")
        for message in ("First", "Second", "Third"):
            self.git(root, "commit", "--quiet", "--allow-empty", "-m", message)

    def test_complete_history_counts_only_commits_reachable_from_head_including_merges(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fixture = ProjectFixture(root)
            self.repository(root)
            self.git(root, "checkout", "--quiet", "-b", "unmerged")
            for message in ("Unmerged first", "Unmerged second"):
                self.git(root, "commit", "--quiet", "--allow-empty", "-m", message)
            self.git(root, "checkout", "--quiet", "main")
            report = stats.collect(fixture.root)
            commits = report["commits"]
            self.assertEqual("complete", commits["status"])
            self.assertEqual(3, commits["reachable_from_head"])
            self.assertEqual(2, commits["lower_bound"])
            self.assertEqual({"en": "> 2 commits", "fr": "+ de 2 commits"}, commits["display"])
            self.assertEqual(self.git(root, "rev-parse", "HEAD"), commits["revision"])
            self.assertEqual(commits["revision"], report["provenance"]["revision"])
            self.git(root, "merge", "--quiet", "--no-ff", "unmerged", "-m", "Merge branch")
            self.assertEqual(6, stats.git_history(root)["reachable_from_head"])

    def test_shallow_history_is_explicitly_partial_without_a_project_total(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            original = root / "original"
            original.mkdir()
            self.repository(original)
            clone = root / "shallow"
            self.git(root, "clone", "--quiet", "--depth", "1", original.as_uri(), str(clone))
            commits = stats.git_history(clone)
            self.assertEqual("partial", commits["status"])
            self.assertEqual(1, commits["reachable_from_head"])
            self.assertIsNone(commits["lower_bound"])
            self.assertIn("shallow", commits["display"]["en"])
            self.assertIn("partiel", commits["display"]["fr"])
            self.assertNotIn("+ de", commits["display"]["fr"])

    def test_missing_git_history_is_unavailable_and_not_advertised_as_zero_commits(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for initialized in (False, True):
                if initialized:
                    self.git(root, "init", "--quiet", "--initial-branch=main")
                with self.subTest(initialized=initialized):
                    commits = stats.git_history(root)
                    self.assertEqual("unavailable", commits["status"])
                    self.assertIsNone(commits["reachable_from_head"])
                    self.assertIsNone(commits["lower_bound"])
                    self.assertIsNone(commits["revision"])
                    self.assertIn("Unavailable", commits["display"]["en"])
                    self.assertIn("Indisponible", commits["display"]["fr"])

    def test_source_archive_inside_another_repository_does_not_borrow_its_history(self):
        with tempfile.TemporaryDirectory() as directory:
            parent = Path(directory)
            self.repository(parent)
            fixture = ProjectFixture(parent / "exported-sources")
            report = stats.collect(fixture.root)
            self.assertEqual("unavailable", report["commits"]["status"])
            self.assertIsNone(report["commits"]["reachable_from_head"])
            self.assertIsNone(report["commits"]["revision"])
            self.assertIsNone(report["provenance"]["revision"])


class UnitInventoryTests(unittest.TestCase):
    def collected_inventory(self, fixture, *, unexpected_ignored=False):
        # This source deliberately contains more apparent #[test] functions than
        # the built harness: registered tests, not regex matches, define active TUs.
        fixture.write("crates/core/src/lib.rs", "#[cfg(never)]\nmod orphan { #[test] fn dead() {} }\n")
        fixture.write("crates/client/src/main.rs", "fn main() {}\n")
        artifacts = [
            fixture.artifact("core", "src/lib.rs", "lib", "core-unit"),
            fixture.artifact("client", "src/main.rs", "bin", "client-unit"),
            fixture.artifact("core", "tests/integration.rs", "test", "integration"),
            fixture.artifact("core", "examples/demo.rs", "example", "example"),
            fixture.artifact("core", "src/lib.rs", "lib", "production", test=False),
            {"reason": "build-finished", "success": True},
        ]
        calls = []

        def execute(command, root, **options):
            calls.append(command)
            if command[0] == "cargo" and command[1] == "test":
                self.assertIn("--message-format=json-render-diagnostics", command)
                self.assertTrue(options["progress"])
                return "\n".join(json.dumps(artifact) for artifact in artifacts)
            if command[0] == "rustc":
                return "rustc 1.89.0\nhost: x86_64-unknown-linux-gnu\n"
            if command == ["cargo", "--version"]:
                return "cargo 1.89.0\n"
            if Path(command[0]).name == "core-unit":
                # Rust 1.89 omits the summary in terse listing mode. Real
                # output from the project's DSP harness established this.
                if "terse" in command:
                    return "" if "--ignored" in command else "first: test\nsecond: test\nslow: test\nmeasurement: benchmark\n"
                if "--ignored" in command:
                    name = "unregistered" if unexpected_ignored else "slow"
                    return f"{name}: test\n\n1 test, 0 benchmarks\n"
                return "first: test\nsecond: test\nslow: test\nmeasurement: benchmark\n\n3 tests, 1 benchmark\n"
            if Path(command[0]).name == "client-unit":
                if "terse" in command:
                    return "" if "--ignored" in command else "first: test\nsecond: test\n"
                return "\n0 tests, 0 benchmarks\n" if "--ignored" in command else "first: test\nsecond: test\n\n2 tests, 0 benchmarks\n"
            self.fail(f"An integration/example or non-test command was invoked: {command}")

        with patch.object(stats, "run", side_effect=execute):
            inventory = stats.inventory(fixture.root)
        return inventory, calls

    def test_only_registered_nonignored_library_and_binary_tests_are_active_and_bodies_never_run(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = ProjectFixture(directory)
            inventory, calls = self.collected_inventory(fixture)
            self.assertEqual((5, 1, 4), (inventory["total"], inventory["ignored"], inventory["active"]))
            rows = {row["name"]: row for row in inventory["by_crate"]}
            self.assertEqual(2, rows["aede-core"]["active"])
            self.assertEqual(2, rows["aede-client"]["active"])
            self.assertFalse(inventory["provenance"]["executed_tests"])
            self.assertIn("--no-run", calls[0])
            self.assertIn("--offline", calls[0])
            for command in calls:
                if command[0] not in {"cargo", "rustc"}:
                    self.assertIn("--list", command)

    def test_ignored_inventory_must_be_a_subset_of_registered_tests(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = ProjectFixture(directory)
            with self.assertRaisesRegex(stats.StatsError, "Ignored test names"):
                self.collected_inventory(fixture, unexpected_ignored=True)

    def test_cached_inventory_survives_documentation_changes_but_refuses_changed_rust_or_forged_counts(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = ProjectFixture(directory)
            inventory, _ = self.collected_inventory(fixture)
            report_path = fixture.write("stats.json", json.dumps({"schema_version": 1, "unit_tests": inventory}))
            fixture.write("docs/manual.md", "# New documentation\n")
            self.assertEqual(4, stats.load_test_inventory(report_path, fixture.root)["active"])
            inventory["active"] += 1
            report_path.write_text(json.dumps({"schema_version": 1, "unit_tests": inventory}), encoding="utf-8")
            with self.assertRaisesRegex(stats.StatsError, "totals disagree"):
                stats.load_test_inventory(report_path, fixture.root)
            inventory["active"] -= 1
            report_path.write_text(json.dumps({"schema_version": 1, "unit_tests": inventory}), encoding="utf-8")
            fixture.write("crates/core/src/lib.rs", "pub fn changed() {}\n")
            with self.assertRaisesRegex(stats.StatsError, "stale"):
                stats.load_test_inventory(report_path, fixture.root)

    def test_truncated_or_duplicate_harness_lists_are_refused(self):
        for output in ("first: test\n", "first: test\n\n2 tests, 0 benchmarks\n", "same: test\nsame: test\n\n2 tests, 0 benchmarks\n"):
            with self.subTest(output=output), self.assertRaises(stats.StatsError):
                stats.listed_tests(output)

    def test_cached_inventory_requires_configuration_and_a_dated_provenance_for_publication(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = ProjectFixture(directory)
            inventory, _ = self.collected_inventory(fixture)
            report_path = fixture.root / "stats.json"
            for missing in ("configuration", "platform", "collected_at"):
                copy = json.loads(json.dumps(inventory))
                if missing == "configuration":
                    del copy[missing]
                elif missing == "platform":
                    del copy["configuration"][missing]
                else:
                    del copy["provenance"][missing]
                report_path.write_text(json.dumps({"schema_version": 1, "unit_tests": copy}), encoding="utf-8")
                with self.subTest(missing=missing), self.assertRaises(stats.StatsError):
                    stats.load_test_inventory(report_path, fixture.root)

    def test_public_count_is_a_strict_rounded_lower_bound_even_at_exact_multiples(self):
        for active, bound in ((0, None), (1, 0), (10, 9), (99, 90), (100, 90), (1500, 1400), (1501, 1500)):
            with self.subTest(active=active):
                self.assertEqual(bound, stats.lower_bound(active))
                if bound is not None:
                    self.assertLess(bound, active)
        self.assertEqual("+ de 1 500 TU actifs", stats.public_labels(1501)["fr"])
        self.assertEqual("> 1,400 active unit tests", stats.public_labels(1500)["en"])
        for invalid in (-1, True, 1.5):
            with self.subTest(invalid=invalid), self.assertRaises(stats.StatsError):
                stats.lower_bound(invalid)

    def test_complete_inventory_lists_unit_integration_and_documentation_without_running_bodies(self):
        with tempfile.TemporaryDirectory() as directory:
            fixture = ProjectFixture(directory)
            fixture.write("crates/core/src/lib.rs", "pub fn run() {}\n")
            fixture.write("crates/client/src/main.rs", "fn main() {}\n")
            artifacts = [fixture.artifact("core", "src/lib.rs", "lib", "core-unit"), fixture.artifact("client", "src/main.rs", "bin", "client-unit"), fixture.artifact("core", "tests/roundtrip.rs", "test", "roundtrip"), fixture.artifact("core", "examples/demo.rs", "example", "demo")]
            calls = []
            def execute(command, root, **options):
                calls.append(command)
                ignored = "--ignored" in command
                if command[0] == "rustc": return "rustc 1.89.0\nhost: x86_64-unknown-linux-gnu\n"
                if command == ["cargo", "--version"]: return "cargo 1.89.0\n"
                if command[0] == "cargo" and "--no-run" in command: return "\n".join(json.dumps(a) for a in artifacts)
                if command[0] == "cargo" and "--doc" in command:
                    self.assertIn("--workspace", command)
                    names = ["slow-guide: test"] if ignored else ["guide: test", "slow-guide: test"]
                    return "   Doc-tests aede_core\n" + "\n".join(names) + f"\n\n{len(names)} tests, 0 benchmarks\n"
                elif Path(command[0]).name == "core-unit": names = ["slow: test"] if ignored else ["one: test", "two: test", "slow: test"]
                elif Path(command[0]).name == "client-unit": names = [] if ignored else ["one: test", "two: test"]
                elif Path(command[0]).name == "roundtrip": names = ["slow: test"] if ignored else ["one: test", "two: test", "slow: test"]
                else: self.fail(f"Unexpected command: {command}")
                self.assertIn("--list", command)
                return "\n".join(names) + f"\n\n{len(names)} tests, 0 benchmarks\n"
            with patch.object(stats, "run", side_effect=execute):
                inventory = stats.inventory(fixture.root, include_all=True)
            self.assertEqual((5, 1, 4), tuple(inventory[k] for k in ("total", "ignored", "active")))
            complete = inventory["all_tests"]
            self.assertEqual((10, 3, 7), tuple(complete[k] for k in ("total", "ignored", "active")))
            rows = {r["name"]: r for r in complete["by_crate"]}
            self.assertEqual([2, 2, 1], [rows["aede-core"][k]["active"] for k in ("unit", "integration", "documentation")])
            self.assertEqual([2, 0, 0], [rows["aede-client"][k]["active"] for k in ("unit", "integration", "documentation")])
            self.assertNotIn("--lib", calls[0])
            self.assertNotIn("--bins", calls[0])
            self.assertFalse(inventory["provenance"]["executed_tests"])
            path = fixture.write("complete.json", json.dumps({"schema_version": 1, "unit_tests": inventory}))
            self.assertEqual(7, stats.load_test_inventory(path, fixture.root)["all_tests"]["active"])
            for mutate in [lambda d: d["by_crate"][0].update(active=99), lambda d: d["all_tests"]["by_crate"][0]["integration"].update(active=True), lambda d: d["all_tests"].update(total=11), lambda d: d["all_tests"]["by_crate"].append(d["all_tests"]["by_crate"][0])]:
                forged = json.loads(json.dumps(inventory)); mutate(forged)
                path.write_text(json.dumps({"schema_version": 1, "unit_tests": forged}), encoding="utf-8")
                with self.assertRaises(stats.StatsError): stats.load_test_inventory(path, fixture.root)

    def test_doctest_inventory_refuses_unknown_duplicate_or_incomplete_cargo_targets(self):
        crates = {"aede-core": Path("/workspace/core")}
        valid = "   Doc-tests aede_core\nguide: test\n\n1 test, 0 benchmarks\n"
        self.assertEqual({"aede-core": {"guide"}}, stats.documented_tests(valid, crates))
        for malformed in [valid.replace("aede_core", "foreign"), valid + valid, valid.replace("1 test, 0 benchmarks", ""), valid.replace("   Doc-tests aede_core\n", "") ]:
            with self.subTest(output=malformed), self.assertRaises(stats.StatsError):
                stats.documented_tests(malformed, crates)

    def test_feature_options_require_an_actual_cargo_inventory(self):
        result = subprocess.run([sys.executable, str(SCRIPT), "--no-default-features"], capture_output=True, text=True)
        self.assertEqual(2, result.returncode)
        self.assertIn("Cargo feature options require --tests", result.stderr)


if __name__ == "__main__":
    unittest.main()

#!/usr/bin/env python3
from __future__ import annotations

import contextlib
import importlib.util
import io
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("check_core_tests", Path(__file__).with_name("check-core-tests.py"))
check = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check)

CARGO = """\
[package]
name = "boardstudio_core"
autotests = false

[[test]]
name = "integration"
path = "tests/integration.rs"

[[test]]
name = "performance"
path = "tests/performance.rs"
"""


class CoreTestRegistrationTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.root = Path(self.directory.name)
        self.addCleanup(self.directory.cleanup)
        self.write("core/Cargo.toml", CARGO)
        self.write("core/tests/integration.rs", '#[path = "matrix_companions.rs"]\nmod matrix_companions;\n')
        self.write("core/tests/matrix_companions.rs", "")
        self.write("core/tests/performance.rs", "")
        self.write("footprints/Cargo.toml", CARGO.replace("boardstudio_core", "boardstudio-footprints"))
        self.write("footprints/tests/integration.rs", '#[path = "golden_forms.rs"]\nmod renamed;\nmod common;\n')
        self.write("footprints/tests/golden_forms.rs", "")
        self.write("footprints/tests/common.rs", "")
        self.write("footprints/tests/performance.rs", "")
        for package, suite in [
            ("application", "session_edits"),
            ("cad/core", "layered_case"),
            ("core/crates/engine", "mechanical_through_engine"),
            ("core/crates/model", "mechanical_pair"),
        ]:
            self.write(f"{package}/Cargo.toml", CARGO)
            self.write(f"{package}/tests/integration.rs", f'mod {suite};\n')
            self.write(f"{package}/tests/{suite}.rs", "")
            self.write(f"{package}/tests/performance.rs", "")

    def write(self, name: str, text: str):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def test_accepts_files_registered_as_targets_or_path_modules(self):
        self.assertEqual(check.unregistered_tests(self.root), [])

    def test_reports_a_file_that_no_target_compiles(self):
        self.write("core/tests/splay_companions.rs", "")
        issues = check.unregistered_tests(self.root)
        self.assertEqual(len(issues), 1)
        self.assertIn("core/tests/splay_companions.rs", issues[0])
        self.assertIn("integration.rs", issues[0])

    def test_reports_unregistered_footprints_files_and_keeps_the_core_message(self):
        self.write("core/tests/orphan.rs", "")
        self.write("footprints/tests/orphan.rs", "")
        self.assertEqual(check.unregistered_tests(self.root), [
            'unregistered-core-test: core/tests/orphan.rs — never compiled; add '
            '`#[path = "orphan.rs"] mod orphan;` to core/tests/integration.rs or a [[test]] target',
            'unregistered-footprints-test: footprints/tests/orphan.rs — never compiled; add '
            '`#[path = "orphan.rs"] mod orphan;` to footprints/tests/integration.rs or a [[test]] target',
        ])

    def test_footprints_accepts_explicit_targets_and_both_module_styles(self):
        self.assertEqual(check.unregistered_tests(self.root), [])
        self.write("footprints/tests/integration.rs", "mod common;\n")
        self.assertEqual(len(check.unregistered_tests(self.root)), 1)
        self.assertIn("footprints/tests/golden_forms.rs", check.unregistered_tests(self.root)[0])

    def test_ignores_support_directories_and_non_rust_files(self):
        self.write("core/tests/support/boundary.rs", "")
        self.write("core/tests/fixtures/data.json", "{}")
        self.assertEqual(check.unregistered_tests(self.root), [])

    def test_a_path_attribute_naming_another_file_does_not_register_this_one(self):
        self.write("core/tests/matrix_companions_extra.rs", "")
        self.assertEqual(len(check.unregistered_tests(self.root)), 1)

    def test_a_commented_out_path_attribute_registers_nothing(self):
        self.write("core/tests/integration.rs", '// #[path = "matrix_companions.rs"]\n/* #[path = "x.rs"] */\n')
        names = [issue for issue in check.unregistered_tests(self.root) if "matrix_companions.rs" in issue]
        self.assertEqual(len(names), 1)

    def test_a_bare_module_declaration_registers_its_own_file(self):
        self.write("core/tests/integration.rs", "mod matrix_companions;\n")
        self.assertEqual(check.unregistered_tests(self.root), [])

    def test_a_path_attribute_registers_the_named_file_not_the_module_name(self):
        self.write("core/tests/other.rs", "")
        self.write("core/tests/integration.rs", '#[path = "other.rs"]\nmod renamed;\n')
        issues = check.unregistered_tests(self.root)
        self.assertEqual(len(issues), 1)
        self.assertIn("matrix_companions.rs", issues[0])

    def test_a_target_without_a_path_uses_its_name(self):
        self.write("core/Cargo.toml", CARGO + '\n[[test]]\nname = "extra"\n')
        self.write("core/tests/extra.rs", "")
        self.assertEqual(check.unregistered_tests(self.root), [])

    def test_multiple_test_roots_each_register_their_submodules(self):
        self.write("core/Cargo.toml", CARGO + '\n[[test]]\nname = "integration_matrix"\npath = "tests/integration_matrix.rs"\n')
        self.write("core/tests/integration_matrix.rs", '#[path = "matrix_anchors.rs"]\nmod matrix_anchors;\n')
        self.write("core/tests/matrix_anchors.rs", "")
        self.assertEqual(check.unregistered_tests(self.root), [])
        self.write("core/tests/stray.rs", "")
        issues = check.unregistered_tests(self.root)
        self.assertEqual(len(issues), 1)
        self.assertIn("core/tests/stray.rs", issues[0])

    def test_a_dot_slash_target_path_is_normalised(self):
        self.write("core/Cargo.toml", CARGO.replace("tests/performance.rs", "./tests/performance.rs"))
        self.assertEqual(check.unregistered_tests(self.root), [])

    def test_reports_orphans_in_every_extended_package_with_slashed_paths(self):
        for package in ["application", "cad/core", "core/crates/engine", "core/crates/model"]:
            self.write(f"{package}/tests/orphan.rs", "")
        self.assertEqual(check.unregistered_tests(self.root), [
            'unregistered-application-test: application/tests/orphan.rs — never compiled; add '
            '`#[path = "orphan.rs"] mod orphan;` to application/tests/integration.rs or a [[test]] target',
            'unregistered-cad-core-test: cad/core/tests/orphan.rs — never compiled; add '
            '`#[path = "orphan.rs"] mod orphan;` to cad/core/tests/integration.rs or a [[test]] target',
            'unregistered-core-crates-engine-test: core/crates/engine/tests/orphan.rs — never compiled; add '
            '`#[path = "orphan.rs"] mod orphan;` to core/crates/engine/tests/integration.rs or a [[test]] target',
            'unregistered-core-crates-model-test: core/crates/model/tests/orphan.rs — never compiled; add '
            '`#[path = "orphan.rs"] mod orphan;` to core/crates/model/tests/integration.rs or a [[test]] target',
        ])

    def test_nested_package_names_never_collide_with_top_level_core(self):
        self.write("cad/core/tests/orphan.rs", "")
        self.write("core/tests/orphan.rs", "")
        issues = check.unregistered_tests(self.root)
        self.assertEqual(len(issues), 2)
        self.assertTrue(issues[0].startswith("unregistered-cad-core-test: cad/core/tests/orphan.rs"))
        self.assertTrue(issues[1].startswith("unregistered-core-test: core/tests/orphan.rs"))

    def test_main_exits_one_with_each_issue_and_zero_when_clean(self):
        errors = io.StringIO()
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(check.main([str(self.root)]), 0)
        self.write("core/tests/orphan.rs", "")
        with contextlib.redirect_stderr(errors), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(check.main([str(self.root)]), 1)
        self.assertIn("orphan.rs", errors.getvalue())


if __name__ == "__main__":
    unittest.main()

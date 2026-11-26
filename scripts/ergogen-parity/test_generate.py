#!/usr/bin/env python3
"""Node-free contract checks for generate.py, the replacement of scripts/test-ergogen-parity.cjs.

--hermetic: offline groups, no upstream checkout, browser, npm or Cargo.
--source:   evaluates cases.cjs in Chrome via ChromeDriver and rebuilds the
            committed fixture byte-for-byte from its recorded upstream poses; no upstream code.
--upstream: opt-in real pinned parser; set ERGOGEN_CHECKOUT (and optionally ERGOGEN_NPM_CACHE).
"""
import base64
import contextlib
import hashlib
import io
import json
import math
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import generate
import host_probe
import verified_runtime

SCRIPT = Path(__file__).with_name('generate.py')
TEXT = generate.FIXTURE.read_text(encoding='utf-8')
TRANSLATED = {
    'id': 'translated-and-turned',
    'boardStudioMatrices': [{'id': 'main', 'rows': 1, 'columns': 1}],
    'mapping': [{'ergogenName': 'm_a_r0', 'matrix': 'main', 'row': 0, 'column': 0}],
}
POINT = {'m_a_r0': {'x': 10, 'y': 20, 'r': 30}}


def fixture():
    return json.loads(TEXT)


def cli(*args, **kwargs):
    env = {'PATH': '/usr/bin:/bin', 'HOME': os.environ.get('TMPDIR', '/tmp'), 'TMPDIR': os.environ.get('TMPDIR', '/tmp')}
    return subprocess.run([sys.executable, '-I', str(SCRIPT), *args], capture_output=True, text=True, env=env, **kwargs)


def git(*args):
    env = {'PATH': '/usr/bin:/bin', 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_CONFIG_GLOBAL': os.devnull}
    subprocess.run(['git', '-c', 'core.hooksPath=/dev/null', '-c', 'commit.gpgsign=false', *args],
                   check=True, capture_output=True, env=env)


class GeneratorContractTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='boardstudio-parity-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.checkout = self.root / 'checkout'
        self.checkout.mkdir()
        self.output = self.root / 'fixture.json'

    def test_translated_point_maps_to_its_matrix_coordinate(self):
        self.assertEqual(generate.collect_expected(TRANSLATED, POINT), [
            {'ergogenName': 'm_a_r0', 'matrix': 'main', 'row': 0, 'column': 0, 'pose': {'x': 10, 'y': 20, 'rotation': 30}}])

    def test_duplicate_point_mappings_are_refused(self):
        with self.assertRaisesRegex(ValueError, '(?i)duplicate.*point'):
            generate.collect_expected({**TRANSLATED, 'mapping': TRANSLATED['mapping'] * 2}, POINT)

    def test_upstream_point_cannot_disappear(self):
        with self.assertRaisesRegex(ValueError, '(?i)unmapped.*extra'):
            generate.collect_expected(TRANSLATED, {**POINT, 'extra': {'x': 0, 'y': 0, 'r': 0}})

    def test_missing_nonfinite_aliased_and_absent_points(self):
        mapping = TRANSLATED['mapping'][0]
        for points, pattern in (({}, 'missing.*m_a_r0'), ({'m_a_r0': {'x': math.nan, 'y': 20, 'r': 30}}, 'finite'),
                                ({'m_a_r0': {'x': None, 'y': 20, 'r': 30}}, 'finite'),
                                ({'m_a_r0': {'x': True, 'y': 20, 'r': 30}}, 'finite')):
            with self.subTest(points=points), self.assertRaisesRegex(ValueError, '(?i)' + pattern):
                generate.collect_expected(TRANSLATED, points)
        with self.assertRaisesRegex(ValueError, '(?i)duplicate.*coordinate'):
            generate.collect_expected({**TRANSLATED, 'mapping': [mapping, {**mapping, 'ergogenName': 'other'}]},
                                      {**POINT, 'other': {'x': 0, 'y': 0, 'r': 0}})
        skipped = {**TRANSLATED, 'mapping': [{**mapping, 'absent': True}]}
        self.assertEqual(generate.collect_expected(skipped, {}), skipped['mapping'])
        for scenario, points, pattern in (
                (skipped, POINT, 'absent'),
                ({**TRANSLATED, 'mapping': [{**mapping, 'absent': 'no'}]}, {}, 'boolean'),
                ({**TRANSLATED, 'boardStudioMatrices': [{'id': 'main', 'rows': 2, 'columns': 1}]}, POINT, 'missing matrix coordinate'),
                ({**TRANSLATED, 'mapping': [{**mapping, 'row': 1}]}, POINT, 'invalid mapped coordinate'),
                ({**TRANSLATED, 'mapping': [{**mapping, 'row': 0.5}]}, POINT, 'invalid mapped coordinate'),
                ({**TRANSLATED, 'boardStudioMatrices': [{'id': 'main', 'rows': True, 'columns': 1}]}, POINT, 'matrix dimensions')):
            with self.subTest(pattern=pattern), self.assertRaisesRegex(ValueError, '(?i)' + pattern):
                generate.collect_expected(scenario, points)

    def test_committed_fixture_is_complete_finite_and_pinned(self):
        value = fixture()
        generate.validate_fixture(value)
        self.assertEqual(value['source']['commit'], '8286e18f18ac064aa6d2ebca9c449bf2f6ba4d37')
        self.assertEqual(value['source']['dependencies'], {'makerjs': '0.18.2', 'mathjs': '15.2.0'})
        self.assertEqual(len(value['cases']), 42)
        self.assertEqual(sum(len(generate.recorded_points(item)) for item in value['cases']), 360)
        for mask in ('none', 'x', 'y', 'r', 'xy', 'xr', 'yr', 'xyr'):
            self.assertTrue(any(item['id'] == f'anchor-follow-{mask}' for item in value['cases']))
        point = lambda case, name: next(e for e in next(i for i in value['cases'] if i['id'] == case)['expected']
                                        if e['ergogenName'] == name)
        self.assertEqual(point('translated-and-turned', 'm_a_r0')['pose'], {'x': 10, 'y': 20, 'rotation': 30})
        self.assertEqual(point('full-heading-not-modulo-180', 'mirror_m_a_r0')['pose']['rotation'], -315)
        self.assertIs(point('skipped-key-carries-and-anchors', 'm_b_r1')['absent'], True)
        self.assertEqual(point('skipped-key-carries-and-anchors', 'probe_a_r0')['pose'], {'x': 21, 'y': 19, 'rotation': 10})
        self.assertEqual(point('linked-partial-follow-reflects-zero', 'mirror_thumb_a_r0')['pose'], {'x': 100, 'y': 30, 'rotation': 0})
        self.assertEqual(point('S15-additive-offset-divergence', 'm_b_r1')['pose']['x'], 19)
        divergence = next(i for i in value['cases'] if i['id'] == 'S15-additive-offset-divergence')
        self.assertEqual(divergence['differences'][0]['pose']['x'], 23)
        padding = next(i for i in value['cases'] if i['id'] == 'S7-padding')
        self.assertEqual(padding['ergogenConfig']['points']['zones']['m']['rows']['r1']['padding'], 22)
        self.assertEqual(padding['boardStudioMatrices'][0]['rowLayout'][2]['padding'], 22)
        for corrupt, pattern in (
                (lambda f: f['boardStudioOnly'][0]['expected'][0]['pose'].update(x=math.nan), 'finite'),
                (lambda f: f['cases'][0]['expected'][0].update(column=1), 'match|coordinate'),
                (lambda f: f['cases'][1].update(id=f['cases'][0]['id']), 'identity'),
                (lambda f: f.update(fixtureVersion=True), 'fixtureVersion'),
                (lambda f: f['source'].update(commit='0' * 40), 'source'),
                (lambda f: divergence_of(f)['differences'][0]['pose'].update(x=19), 'divergence'),
                (lambda f: f['boardStudioOnly'][0].update(basis=''), 'basis'),
                (lambda f: f['cases'][0].update(comparison='close'), 'comparison')):
            changed = fixture()
            corrupt(changed)
            with self.subTest(pattern=pattern), self.assertRaisesRegex(ValueError, '(?i)' + pattern):
                generate.validate_fixture(changed)

    def test_render_is_json_stringify_exact(self):
        self.assertEqual(generate.render(fixture()), TEXT)
        for value, text in ((1e-6, '0.000001'), (1e-7, '1e-7'), (1e21, '1e+21'), (1e20, '100000000000000000000'),
                            (123.0, '123'), (-0.0, '0'), (2.598076211353316, '2.598076211353316'), (-315, '-315'),
                            (5e-324, '5e-324'), (1.7976931348623157e308, '1.7976931348623157e+308'),
                            (0.000001234, '0.000001234'), (10**22, '1e+22'), (math.nan, 'null'), (-1.5e-7, '-1.5e-7')):
            with self.subTest(value=value):
                self.assertEqual(generate.js_json(value), text)
        self.assertEqual(generate.js_json({'b': 1, '2': [], '10': {}, '01': 'q"\\\n\x01 \ud800'}),
                         '{"2":[],"10":{},"b":1,"01":"q\\"\\\\\\n\\u0001 \\ud800"}')
        self.assertEqual(generate.js_json({'a': [1, {'b': None}], 'c': {}}, '  '),
                         '{\n  "a": [\n    1,\n    {\n      "b": null\n    }\n  ],\n  "c": {}\n}')
        with self.assertRaises(TypeError):
            generate.js_json({'a': object()})

    def test_catalogue_json_matches_javascript(self):
        # Expected numeric spellings come from JavaScript Number-to-string conversion.
        for number, expected in (
            (1.0, "1"), (0.5, "0.5"), (100.0, "100"), (1e300, "1e+300"),
            (0.00001, "0.00001"), (1.23e-6, "0.00000123"), (1.5e-10, "1.5e-10"),
            (123456789012345680000.0, "123456789012345680000"), (12345.678, "12345.678"),
        ):
            with self.subTest(number=number):
                self.assertEqual(generate.catalogue_json.number(number), expected)

    def test_integer_like_keys_come_first_in_ascending_order(self):
        text = generate.catalogue_json.dumps({"b": 1, "10": 2, "2": 3, "a": 4, "01": 5})
        self.assertEqual(text, '{\n  "2": 3,\n  "10": 2,\n  "b": 1,\n  "a": 4,\n  "01": 5\n}')

    def test_layout_matches_json_stringify(self):
        self.assertEqual(generate.catalogue_json.dumps({"a": [1, 2.0, {"b": None}], "c": {}, "d": [], "é": True}),
                         '{\n  "a": [\n    1,\n    2,\n    {\n      "b": null\n    }\n  ],\n  "c": {},\n  "d": [],\n  "é": true\n}')

    def test_pin_minimal_lock_and_install_policy(self):
        package_root = generate.ROOT / 'scripts/ergogen-parity'
        self.assertEqual(json.loads((package_root / 'package.json').read_text())['dependencies'], generate.SOURCE['dependencies'])
        lock = json.loads((package_root / 'package-lock.json').read_text())
        self.assertEqual(lock['packages']['']['dependencies'], generate.SOURCE['dependencies'])
        self.assertFalse(any(name.endswith(('hull', 'kle-serial', 'node_modules/ergogen')) for name in lock['packages']))
        self.assertRegex((package_root / '.npmrc').read_text(), '(?m)^ignore-scripts=true$')
        with mock.patch.object(subprocess, 'run') as run, self.assertRaisesRegex(ValueError, '(?i)outside.*repository'):
            generate.bootstrap(generate.ROOT / 'not-a-checkout')
        run.assert_not_called()
        with self.assertRaisesRegex(ValueError, '(?i)outside.*repository'):
            generate.generate(generate.ROOT)

    def test_cli_rejects_invalid_checkout_before_writing_or_building(self):
        run = cli('--cache', str(self.checkout), '--output', str(self.output))
        self.assertNotEqual(run.returncode, 0)
        self.assertRegex(run.stderr, '(?i)pinned|checkout|git')
        self.assertFalse(self.output.exists())
        with mock.patch.object(host_probe.browser_tools, 'run_provider_page') as launch, \
                contextlib.redirect_stderr(io.StringIO()) as stderr:
            self.assertEqual(generate.main(['--cache', str(self.checkout), '--output', str(self.output)]), 1)
        launch.assert_not_called()
        self.assertIn('Ergogen fixture generation failed', stderr.getvalue())
        self.assertEqual(sorted(self.root.iterdir()), [self.checkout])
        help_run = cli('--help')
        self.assertEqual(help_run.returncode, 0)
        self.assertIn('--cache', help_run.stdout)

    def test_cli_cannot_overwrite_legacy_oracle_or_checkout(self):
        original = generate.LEGACY.read_bytes() if generate.LEGACY.exists() else None
        link = self.root / 'link.json'
        link.symlink_to(generate.LEGACY)
        for output, pattern in ((generate.LEGACY, 'current.*oracle'), (link, 'current.*oracle'),
                                (self.checkout / 'fixture.json', 'pinned source checkout')):
            with self.subTest(output=output):
                run = cli('--cache', str(self.checkout), '--output', str(output))
                self.assertNotEqual(run.returncode, 0)
                self.assertRegex(run.stderr, '(?i)' + pattern)
        self.assertEqual(generate.LEGACY.read_bytes() if generate.LEGACY.exists() else None, original)
        self.assertTrue(link.is_symlink())
        self.assertEqual(list(self.checkout.iterdir()), [])

    def test_cli_does_not_move_or_use_a_checkout_at_another_head(self):
        git('init', '--quiet', str(self.checkout))
        git('-C', str(self.checkout), '-c', 'user.name=Fixture test', '-c', 'user.email=fixture@example.invalid',
            'commit', '--quiet', '--allow-empty', '-m', 'Unrelated fixture commit')
        head = (self.checkout / '.git/HEAD').read_text()
        run = cli('--cache', str(self.checkout), '--output', str(self.output))
        self.assertNotEqual(run.returncode, 0)
        self.assertIn('pinned Ergogen commit', run.stderr)
        self.assertFalse(self.output.exists())
        self.assertEqual((self.checkout / '.git/HEAD').read_text(), head)

    def test_atomic_output_preserves_unrelated_files_and_cleans_failures(self):
        unrelated = self.root / f'fixture.json.tmp-{os.getpid()}'
        unrelated.write_text('unrelated file\n')
        generate.write_fixture(self.output, 'new fixture\n')
        self.assertEqual(self.output.read_text(), 'new fixture\n')
        blocked = self.root / 'directory'
        (blocked / 'inside').mkdir(parents=True)
        with self.assertRaises(OSError):
            generate.write_fixture(blocked, 'never\n')
        self.assertEqual(unrelated.read_text(), 'unrelated file\n')
        self.assertEqual(sorted(path.name for path in self.root.iterdir()),
                         sorted(['checkout', 'directory', 'fixture.json', unrelated.name]))

    def test_output_permissions_follow_umask(self):
        old = os.umask(0o022)
        try:
            generate.write_fixture(self.output, 'fixture\n')
            self.assertEqual(self.output.stat().st_mode & 0o777, 0o644)
            self.output.chmod(0o640)
            generate.write_fixture(self.output, 'replacement\n')
            self.assertEqual(self.output.stat().st_mode & 0o777, 0o644)
        finally:
            os.umask(old)

    def test_cli_rejects_unverified_prepared_runtime(self):
        with mock.patch.object(generate, 'generate') as run, contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit):
                generate.main(['--cache', str(self.checkout), '--output', str(self.output),
                               '--prepared-runtime', str(self.root)])
        run.assert_not_called()

    def test_atomic_output_renames_within_destination_directory(self):
        replace = os.replace

        def same_directory(source, destination):
            if Path(source).parent != Path(destination).parent:
                raise OSError(18, 'cross-directory rename denied')
            replace(source, destination)

        with mock.patch.object(generate.os, 'replace', side_effect=same_directory):
            generate.write_fixture(self.output, 'fixture\n')
        self.assertEqual(self.output.read_text(), 'fixture\n')

    def test_oracle_results_fail_closed(self):
        value = fixture()
        source = {'cases': [{k: v for k, v in item.items() if k != 'expected'} for item in value['cases']],
                  'boardStudioOnly': value['boardStudioOnly']}
        actual = [generate.recorded_points(item) for item in value['cases']]
        self.assertEqual(generate.render(generate.assemble(source, actual)), TEXT)
        first = next(iter(actual[0]))
        for name, change in (('count', lambda a, s: a.pop()), ('missing', lambda a, s: a[0].pop(first)),
                             ('extra', lambda a, s: a[0].update(extra={'x': 0, 'y': 0, 'r': 0})),
                             ('null', lambda a, s: a[0][first].update(x=None)),
                             ('non-object', lambda a, s: a.__setitem__(0, [])),
                             ('duplicate-case', lambda a, s: s['cases'][1].update(id=s['cases'][0]['id']))):
            bad_actual, bad_source = json.loads(json.dumps(actual)), json.loads(json.dumps(source))
            change(bad_actual, bad_source)
            with self.subTest(name=name), self.assertRaises(ValueError):
                generate.assemble(bad_source, bad_actual)
        payload = json.dumps({**source, 'actual': actual})
        entry = {'suite': host_probe.SUITE, 'case': 'generate', 'ok': True, 'json': payload}
        self.assertEqual(host_probe.validate_payload(json.dumps({host_probe.SUITE: [entry]}), 'generate')['actual'], actual)
        for bad in ({**entry, 'case': 'source'}, {**entry, 'ok': 1}, {**entry, 'json': json.loads(payload)},
                    {**entry, 'json': json.dumps(source)}, {**entry, 'json': payload.replace('19', 'NaN', 1)},
                    {**entry, 'json': '{"cases":[],"cases":[],"boardStudioOnly":[],"actual":[]}'}, {**entry, 'extra': 1}):
            with self.subTest(bad=str(bad)[:80]), self.assertRaises(ValueError):
                host_probe.validate_payload(json.dumps({host_probe.SUITE: [bad]}), 'generate')

    def test_cli_failures_never_write_and_success_is_exact(self):
        self.output.write_text('previous\n')
        with mock.patch.object(generate, 'bootstrap'), contextlib.redirect_stderr(io.StringIO()), \
                contextlib.redirect_stdout(io.StringIO()):
            with mock.patch.object(generate, 'generate', side_effect=RuntimeError('browser failed (1)')):
                self.assertEqual(generate.main(['--cache', str(self.checkout), '--output', str(self.output)]), 1)
            self.assertEqual(self.output.read_text(), 'previous\n')
            with mock.patch.object(generate, 'generate', return_value=fixture()):
                self.assertEqual(generate.main(['--cache', str(self.checkout), '--output', str(self.output), '--check']), 1)
                self.assertEqual(self.output.read_text(), 'previous\n')
                self.assertEqual(generate.main(['--cache', str(self.checkout), '--output', str(self.output)]), 0)
                self.assertEqual(self.output.read_text(encoding='utf-8'), TEXT)
                self.assertEqual(generate.main(['--cache', str(self.checkout), '--output', str(self.output), '--check']), 0)
                self.assertEqual(generate.main(['--cache', str(self.checkout), '--output', str(self.root / 'none.json'),
                                                '--check']), 1)
        self.assertEqual(sorted(path.name for path in self.root.iterdir()), ['checkout', 'fixture.json'])


    def test_sandbox_rejects_invalid_inputs_before_build(self):
        import sandbox_generate
        with mock.patch.object(sandbox_generate, 'verified_chrome', return_value=Path('/chrome')), \
                mock.patch.object(sandbox_generate, 'locked_archives'), \
                mock.patch.object(sandbox_generate.verified_runtime, 'verified_runtime', side_effect=ValueError('corrupt')), \
                mock.patch.object(sandbox_generate, 'verified_chromedriver', return_value=Path('/d')), \
                mock.patch.object(subprocess, 'run') as launch, \
                mock.patch.object(sys, 'argv', ['sandbox_generate.py', '--cache', str(self.checkout),
                                               '--temp-parent', str(self.root), '--check']), \
                contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(sandbox_generate.main(), 1)
        launch.assert_not_called()

    def test_sandbox_never_binds_destination_writable(self):
        import sandbox_generate
        staging = self.root / 'scratch'
        argv = sandbox_generate.command(staging, self.checkout, Path('/d'), Path('/c/chrome'), self.output, False)
        writable = [argv[i + 1] for i, item in enumerate(argv[:-1]) if item == '--bind']
        self.assertNotIn(str(self.output.parent), writable)
        self.assertEqual(writable, [str(staging / 'output')])

    def test_sandbox_verifies_chrome_and_isolates_the_run(self):
        import hashlib
        import zipfile
        import sandbox_generate
        archive, tree = self.root / 'chrome.zip', self.root / 'tree'
        with zipfile.ZipFile(archive, 'w') as bundle:
            bundle.writestr('chrome-linux64/chrome', b'binary')
            bundle.writestr('chrome-linux64/lib/x.so', b'library')
        (tree / 'chrome-linux64/lib').mkdir(parents=True)
        (tree / 'chrome-linux64/chrome').write_bytes(b'binary')
        (tree / 'chrome-linux64/lib/x.so').write_bytes(b'library')
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        self.assertEqual(sandbox_generate.verified_chrome(tree, archive, digest), tree / 'chrome-linux64/chrome')
        for change in ('hash', 'byte', 'longer', 'extra', 'symlink'):
            with self.subTest(change=change):
                if change == 'byte': (tree / 'chrome-linux64/chrome').write_bytes(b'binarY')
                if change == 'longer': (tree / 'chrome-linux64/chrome').write_bytes(b'binary+')
                if change == 'extra': (tree / 'chrome-linux64/lib/evil.so').write_bytes(b'')
                if change == 'symlink':
                    (tree / 'chrome-linux64/lib/x.so').unlink()
                    (tree / 'chrome-linux64/lib/x.so').symlink_to(self.output)
                    self.output.write_bytes(b'library')
                with self.assertRaises(ValueError):
                    sandbox_generate.verified_chrome(tree, archive, '0' * 64 if change == 'hash' else digest)
                (tree / 'chrome-linux64/chrome').write_bytes(b'binary')
                (tree / 'chrome-linux64/lib/evil.so').unlink(missing_ok=True)
        argv = sandbox_generate.command(self.root, self.checkout, Path('/d'), Path('/c/chrome'), self.output, True)
        self.assertEqual(argv[:4], ['unshare', '--user', '--map-root-user', '--net'])
        self.assertIn('--clearenv', argv)
        self.assertNotIn('--share-net', argv)
        self.assertEqual(argv[argv.index('/usr/bin/node') - 2:argv.index('/usr/bin/node')], ['--ro-bind', '/dev/null'])
        self.assertEqual(argv[argv.index(str(self.root / 'output')) - 1], '--bind')  # private staging only
        self.assertEqual(argv[argv.index('CHROMEDRIVER') + 1], '/d')
        self.assertNotIn('--check', argv)


class HostBoundaryTests(unittest.TestCase):
    def test_prepared_runtime_is_used_without_repreparing(self):
        prepared = Path('/prepared')
        server = mock.MagicMock()
        server.server_port = 1234
        with mock.patch.object(verified_runtime, 'verified_runtime') as prepare, \
                mock.patch.object(host_probe, 'serve', return_value=server) as serve, \
                mock.patch.object(host_probe.threading, 'Thread'), \
                mock.patch.object(host_probe.browser_tools, 'run_provider_page', return_value={}), \
                mock.patch.object(host_probe, 'validate_payload', return_value={'ok': True}):
            self.assertEqual(host_probe.run('/unused', '/unused', 'generate',
                                            prepared=prepared), {'ok': True})
        prepare.assert_not_called()
        serve.assert_called_once_with(prepared, 'generate')

    @staticmethod
    def fixture_reference():
        return [{'case': item['id'], 'config': item['ergogenConfig'],
                 'result': generate.recorded_points(item)} for item in fixture()['cases']]

    def test_case_inventory_and_values_fail_closed(self):
        reference = self.fixture_reference()
        entries = [{'suite': host_probe.SUITE, 'case': item['case'], 'ok': True, 'result': item['result']}
                   for item in reference]
        self.assertEqual(host_probe.validate_output(json.dumps({host_probe.SUITE: entries}), reference),
                         [item['result'] for item in reference])
        for change in ('altered', 'missing', 'extra', 'nonfinite', 'empty', 'missing-case', 'duplicate-case'):
            bad = json.loads(json.dumps(entries))
            points = bad[0]['result']
            if change == 'altered': points['m_a_r0']['x'] += 1
            elif change == 'missing': del bad[1]['result'][next(iter(bad[1]['result']))]
            elif change == 'extra': points['extra'] = {'x': 0, 'y': 0, 'r': 0}
            elif change == 'nonfinite': points['m_a_r0']['x'] = math.nan
            elif change == 'empty': bad[0]['result'] = {}
            elif change == 'missing-case': bad.pop()
            else: bad[1]['case'] = bad[0]['case']
            with self.subTest(change=change), self.assertRaises(ValueError):
                host_probe.validate_output(json.dumps({host_probe.SUITE: bad}), reference)

    def test_rejects_malformed_successful_driver_results(self):
        entry = {'suite': host_probe.SUITE, 'case': 'pinned-parser', 'ok': True,
                 'result': {'m_a_r0': {'x': 10, 'y': 20, 'r': 30}}}
        self.assertEqual(host_probe.validate_output(json.dumps({host_probe.SUITE: [entry]})), entry['result'])
        invalid = [{}, {'extra': {'x': 10, 'y': 20, 'r': 30}},
                   {'m_a_r0': {'x': '10', 'y': 20, 'r': 30}},
                   {'m_a_r0': {'x': 10, 'y': 20}},
                   {'m_a_r0': {'x': True, 'y': 20, 'r': 30}},
                   {'m_a_r0': {'x': math.nan, 'y': 20, 'r': 30}},
                   {'m_a_r0': {'x': math.inf, 'y': 20, 'r': 30}}]
        for value in invalid:
            with self.subTest(value=value), self.assertRaises(ValueError):
                host_probe.validate_output(json.dumps({host_probe.SUITE: [{**entry, 'result': value}]}))

    def test_unknown_mode_fails_before_preparing(self):
        with mock.patch.object(verified_runtime, 'verified_runtime') as prepare:
            with self.assertRaisesRegex(ValueError, 'mode'):
                host_probe.run('/unused', '/unused', mode='typo')
        prepare.assert_not_called()


def archive(members):
    result = io.BytesIO()
    with tarfile.open(fileobj=result, mode="w:gz") as tar:
        for name, data in members:
            info = tarfile.TarInfo(name)
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
    return result.getvalue()


class VerifiedRuntimeTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="ergogen-runtime-test-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.checkout = self.root / "checkout"
        self.checkout.mkdir()
        self.pin = "1" * 40
        self.status = b""
        self.source = archive([("package.json", b'{"version":"4.2.1"}'), ("points.js", b"pinned source")])
        self.tree = b"".join(
            b"100644 blob " + hashlib.sha1(b"blob " + str(len(data)).encode() + b"\0" + data).hexdigest().encode()
            + b"\t" + name.encode() + b"\0"
            for name, data in (("package.json", b'{"version":"4.2.1"}'), ("points.js", b"pinned source"))
        )
        self.cache = self.root / "cache"
        self.lock = self.root / "lock.json"
        self.package = self.root / "package.json"
        self.package.write_text(json.dumps({"dependencies": {"example": "1.0.0"}}))
        self.data = archive([("package/package.json", b'{"name":"example","version":"1.0.0"}'), ("package/index.js", b"module source")])
        self.set_archive(self.data)
        self.pin_patch = mock.patch.object(verified_runtime, "PIN", self.pin)
        self.lock_patch = mock.patch.object(verified_runtime, "LOCK", self.lock)
        self.package_patch = mock.patch.object(verified_runtime, "PACKAGE", self.package)
        self.git_patch = mock.patch.object(verified_runtime, "git", side_effect=self.fake_git)
        self.pin_patch.start()
        self.lock_patch.start()
        self.package_patch.start()
        self.git_patch.start()
        self.addCleanup(self.pin_patch.stop)
        self.addCleanup(self.lock_patch.stop)
        self.addCleanup(self.package_patch.stop)
        self.addCleanup(self.git_patch.stop)

    def fake_git(self, checkout, *args):
        if checkout != self.checkout:
            raise subprocess.CalledProcessError(128, "git")
        if args == ("rev-parse", "--show-toplevel"):
            return os.fsencode(self.checkout)
        if args == ("rev-parse", "HEAD"):
            return self.pin.encode()
        if args == ("config", "--null", "--name-only", "--list"):
            return b""
        if args == ("ls-files", "-v", "-z"):
            return b"H points.js\0"
        if args[0] == "status":
            return self.status
        if args[0] == "archive":
            return self.source
        if args[0] == "ls-tree":
            return self.tree
        raise AssertionError(args)

    def set_archive(self, data):
        digest = hashlib.sha512(data).digest()
        name = digest.hex()
        self.archive_path = self.cache / name[:2] / name[2:4] / name[4:]
        self.archive_path.parent.mkdir(parents=True, exist_ok=True)
        self.archive_path.write_bytes(data)
        self.lock.write_text(json.dumps({"lockfileVersion": 3, "packages": {"": {"dependencies": {"example": "1.0.0"}}, "node_modules/example": {
            "version": "1.0.0", "resolved": "https://registry.npmjs.org/example/-/example-1.0.0.tgz", "integrity": "sha512-" + base64.b64encode(digest).decode()
        }}}))

    def test_authenticated_source_archive_and_cleanup(self):
        with verified_runtime.verified_runtime(self.checkout, self.cache, self.root) as prepared:
            self.assertEqual((prepared / "upstream/points.js").read_text(), "pinned source")
            self.assertEqual((prepared / "node_modules/example/index.js").read_text(), "module source")
            self.assertTrue(prepared.exists())
        self.assertFalse(prepared.exists())

    def test_rejects_dirty_wrong_head_invalid_and_git_failure(self):
        self.status = b"?? untracked"
        with self.assertRaisesRegex(ValueError, "untracked"):
            with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                self.fail("dirty checkout accepted")
        self.status = b""
        with mock.patch.object(verified_runtime, "PIN", "0" * 40):
            with self.assertRaisesRegex(ValueError, "pinned Ergogen commit"):
                with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                    self.fail("wrong HEAD accepted")
        with self.assertRaises(subprocess.CalledProcessError):
            with verified_runtime.verified_runtime(self.root, self.cache, self.root):
                self.fail("invalid checkout accepted")
        with mock.patch.object(verified_runtime, "git", side_effect=OSError("git unavailable")):
            with self.assertRaisesRegex(OSError, "git unavailable"):
                with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                    self.fail("git failure accepted")

    def test_rejects_corrupt_archive_and_cleans_private_tree(self):
        self.archive_path.write_bytes(self.data + b"corruption")
        with self.assertRaisesRegex(ValueError, "integrity mismatch"):
            with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                self.fail("corrupt archive accepted")
        self.assertEqual(list(self.root.glob("ergogen-verified-*")), [])

    def test_rejects_modified_or_missing_git_archive_content(self):
        for source in (
            archive([("package.json", b'{"version":"4.2.1"}'), ("points.js", b"modified")]),
            archive([("package.json", b'{"version":"4.2.1"}')]),
        ):
            self.source = source
            with self.subTest(source=source), self.assertRaisesRegex(ValueError, "Pinned source"):
                with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                    self.fail("modified source archive accepted")

    def test_rejects_archive_traversal_and_wrong_version(self):
        self.set_archive(archive([("package/../../escape", b"bad")]))
        with self.assertRaisesRegex(ValueError, "Unsafe archive path"):
            with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                self.fail("unsafe archive accepted")
        self.assertFalse((self.root / "escape").exists())
        self.set_archive(archive([("package/package.json", b'{"name":"example","version":"wrong"}')]))
        with self.assertRaisesRegex(ValueError, "version mismatch"):
            with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                self.fail("wrong version accepted")

    def test_rejects_hidden_index_changes(self):
        for flags in (b"h points.js\0", b"S points.js\0"):
            with self.subTest(flags=flags), mock.patch.object(verified_runtime, "git", side_effect=lambda checkout, *args:
                    flags if args == ("ls-files", "-v", "-z") else self.fake_git(checkout, *args)):
                with self.assertRaisesRegex(ValueError, "hidden index"):
                    with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                        self.fail("hidden index changes accepted")

    def test_inherited_git_redirect_does_not_replace_checkout(self):
        self.git_patch.stop()
        with mock.patch.dict(os.environ, {"GIT_DIR": "/nonexistent", "GIT_WORK_TREE": "/nonexistent"}), \
             mock.patch.object(verified_runtime.subprocess, "check_output", return_value=b"ok") as run:
            verified_runtime.git(self.checkout, "status")
        self.assertNotIn("GIT_DIR", run.call_args.kwargs["env"])
        self.assertNotIn("GIT_WORK_TREE", run.call_args.kwargs["env"])

    def test_rejects_temporary_parent_inside_checkout(self):
        for parent in (self.checkout, None):
            with self.subTest(parent=parent), mock.patch.dict(os.environ, {'TMPDIR': str(self.checkout)}):
                with self.assertRaisesRegex(ValueError, "Temporary"):
                    with verified_runtime.verified_runtime(self.checkout, self.cache, parent):
                        self.fail("checkout used as temporary parent")
        self.assertEqual(list(self.checkout.iterdir()), [])

    def test_rejects_incomplete_lock_before_yield(self):
        for packages in ({"": {}}, {"": {"dependencies": {"example": "1.0.0"}},
                                     "node_modules/example": {"version": "1.0.0", "resolved": "https://registry.npmjs.org/example/-/example-1.0.0.tgz", "dependencies": {"missing": "1.0.0"}}}):
            self.lock.write_text(json.dumps({"lockfileVersion": 3, "packages": packages}))
            with self.subTest(packages=packages), self.assertRaisesRegex(ValueError, "dependencies|dependency"):
                with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                    self.fail("incomplete lock accepted")

    def test_rejects_archive_with_unlisted_dependency(self):
        self.set_archive(archive([('package/package.json', b'{"name":"example","version":"1.0.0","dependencies":{"missing":"1"}}')]))
        with self.assertRaisesRegex(ValueError, 'dependency mismatch'):
            with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                self.fail('archive with unlisted dependency accepted')

    def test_rejects_wrong_package_identity(self):
        self.set_archive(archive([('package/package.json', b'{"name":"different","version":"1.0.0"}')]))
        with self.assertRaisesRegex(ValueError, 'name mismatch'):
            with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                self.fail('wrong package accepted')

    def test_rejects_nonempty_optional_peer_or_bundled_dependencies(self):
        for field in ('optionalDependencies', 'peerDependencies', 'bundleDependencies', 'bundledDependencies'):
            package = {'name': 'example', 'version': '1.0.0', field: {'other': '1.0.0'}}
            self.set_archive(archive([('package/package.json', json.dumps(package).encode())]))
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, 'Unsupported optional'):
                with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                    self.fail('unsupported dependencies accepted')
            self.assertEqual(list(self.root.glob('ergogen-verified-*')), [])

    def test_accepts_empty_optional_peer_and_dev_dependencies(self):
        package = {'name': 'example', 'version': '1.0.0', 'optionalDependencies': {},
                   'peerDependencies': {}, 'devDependencies': {'development-only': '1.0.0'}}
        self.set_archive(archive([('package/package.json', json.dumps(package).encode())]))
        with verified_runtime.verified_runtime(self.checkout, self.cache, self.root) as prepared:
            self.assertTrue((prepared / 'node_modules/example/package.json').is_file())

    def test_default_temp_selection_does_not_probe_inside_checkout(self):
        original_open = os.open
        calls = []
        def observed_open(path, *args, **kwargs):
            calls.append(Path(path))
            return original_open(path, *args, **kwargs)
        with mock.patch.dict(os.environ, {'TMPDIR': str(self.checkout)}), \
                mock.patch.object(tempfile, 'tempdir', None), mock.patch.object(os, 'open', side_effect=observed_open):
            with self.assertRaisesRegex(ValueError, 'Temporary'):
                with verified_runtime.verified_runtime(self.checkout, self.cache):
                    self.fail('protected default temp accepted')
        self.assertFalse(any(path.is_relative_to(self.checkout) for path in calls), calls)

    def test_rejects_nested_node_modules_in_package_archive(self):
        data = archive([('package/node_modules/example/index.js', b'unlocked code')])
        with self.assertRaisesRegex(ValueError, 'node_modules'):
            verified_runtime.extract(data, self.root, strip_root=True)
        self.assertFalse((self.root / 'node_modules').exists())

    def test_rejects_archive_links_and_absolute_paths(self):
        for kind in (tarfile.SYMTYPE, tarfile.LNKTYPE, None):
            payload = io.BytesIO()
            with tarfile.open(fileobj=payload, mode='w:gz') as tar:
                entry = tarfile.TarInfo('package/link' if kind else '/absolute')
                if kind:
                    entry.type = kind
                    entry.linkname = 'target'
                tar.addfile(entry)
            self.set_archive(payload.getvalue())
            with self.subTest(kind=kind), self.assertRaisesRegex(ValueError, 'Unsupported archive member|Unsafe archive path'):
                with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                    self.fail('unsafe archive accepted')
            self.assertEqual(list(self.root.glob('ergogen-verified-*')), [])

    def test_git_status_does_not_refresh_index(self):
        self.git_patch.stop()
        def git(*args):
            return subprocess.check_output(['git', '-C', str(self.checkout), *args], stderr=subprocess.PIPE)
        git('init', '-q')
        git('config', 'user.email', 'test@example.invalid')
        git('config', 'user.name', 'Test')
        (self.checkout / 'points.js').write_text('original')
        git('add', 'points.js')
        git('commit', '-qm', 'initial')
        index = self.checkout / '.git/index'
        before = (index.read_bytes(), index.stat().st_mtime_ns)
        self.assertFalse(verified_runtime.git(self.checkout, 'status', '--porcelain', '--untracked-files=all').strip())
        self.assertEqual((index.read_bytes(), index.stat().st_mtime_ns), before)

    def test_checkout_filter_cannot_execute_during_validation(self):
        self.git_patch.stop()
        def git(*args):
            return subprocess.check_output(['git', '-C', str(self.checkout), *args], stderr=subprocess.PIPE)
        git('init', '-q')
        git('config', 'user.email', 'test@example.invalid')
        git('config', 'user.name', 'Test')
        (self.checkout / 'points.js').write_text('original')
        git('add', 'points.js')
        git('commit', '-qm', 'initial')
        pin = git('rev-parse', 'HEAD').decode().strip()
        marker = self.root / 'filter-executed'
        git('config', 'filter.untrusted.clean', f'sh -c "touch {marker}; cat"')
        (self.checkout / '.git/info/attributes').write_text('points.js filter=untrusted\n')
        (self.checkout / 'points.js').write_text('changed!')
        with mock.patch.object(verified_runtime, 'PIN', pin):
            with self.assertRaises((ValueError, subprocess.CalledProcessError)):
                with verified_runtime.verified_runtime(self.checkout, self.cache, self.root):
                    self.fail('untrusted checkout accepted')
        self.assertFalse(marker.exists(), 'checkout filter was executed')


class LockValidationTests(unittest.TestCase):
    def test_supported_ranges_and_unsupported_forms(self):
        cases = [('4.2.2', '^4.2.1', True), ('5.0.0', '^4.2.1', False),
                 ('0.0.6', '^0.0.6', True), ('0.0.7', '^0.0.6', False),
                 ('0.7.36', '^0.7.34', True), ('0.8.0', '^0.7.0', False),
                 ('0.0.1', '^0.0.0', False), ('7.10.14', '*', True),
                 ('0.18.3', '0.18.2', False)]
        for version, spec, expected in cases:
            with self.subTest(version=version, spec=spec):
                self.assertEqual(verified_runtime.satisfies(version, spec), expected)
        for spec in ('~4.2.1', '4.x', '>=4 <5', '^4.2', '^4.2.1 || ^5.0.0',
                     '=4.2.1', 'v4.2.1', '^4.2.1-beta', 'latest', 'npm:typed-function@4', ''):
            with self.subTest(spec=spec), self.assertRaises(ValueError):
                verified_runtime.satisfies('4.2.2', spec)
        for version in ('4.2.2-rc.1', '01.2.3', '9007199254740992.0.0'):
            with self.subTest(version=version), self.assertRaises(ValueError):
                verified_runtime.satisfies(version, '*')

    def test_real_lock_and_incompatible_transitive_version(self):
        lock = json.loads(verified_runtime.LOCK.read_text())
        manifest = json.loads(verified_runtime.PACKAGE.read_text())
        verified_runtime.check_lock(lock, manifest)
        for version in ('5.0.0', '4.2.0'):
            changed = json.loads(json.dumps(lock))
            changed['packages']['node_modules/typed-function']['version'] = version
            changed['packages']['node_modules/typed-function']['resolved'] = f'https://registry.npmjs.org/typed-function/-/typed-function-{version}.tgz'
            with self.subTest(version=version), self.assertRaisesRegex(ValueError, 'typed-function'):
                verified_runtime.check_lock(changed, manifest)
        changed['packages']['node_modules/typed-function']['version'] = '4.99.0'
        changed['packages']['node_modules/typed-function']['resolved'] = 'https://registry.npmjs.org/typed-function/-/typed-function-4.99.0.tgz'
        verified_runtime.check_lock(changed, manifest)

    def test_rejects_unsupported_lock_features_and_unreachable_packages(self):
        lock = json.loads(verified_runtime.LOCK.read_text())
        manifest = json.loads(verified_runtime.PACKAGE.read_text())
        for change in ('lock-version', 'unreachable', 'optional', 'non-registry', 'override', 'bad-path'):
            changed, changed_manifest = json.loads(json.dumps(lock)), dict(manifest)
            if change == 'lock-version': changed['lockfileVersion'] = 2
            elif change == 'unreachable': changed['packages']['node_modules/hull'] = {'version': '1.0.0', 'resolved': 'https://registry.npmjs.org/hull/-/hull-1.0.0.tgz'}
            elif change == 'optional': changed['packages']['node_modules/mathjs']['optional'] = True
            elif change == 'non-registry': changed['packages']['node_modules/mathjs']['resolved'] = 'file:mathjs.tgz'
            elif change == 'override': changed_manifest['overrides'] = {'mathjs': '1'}
            elif change == 'bad-path': changed['packages']['node_modules/@types'] = {'version': '1.0.0'}
            with self.subTest(change=change), self.assertRaises(ValueError):
                verified_runtime.check_lock(changed, changed_manifest)

    def test_rejects_url_delimiters_in_package_names(self):
        for name in ('x?y', 'x#y', 'x%2fy', '@bad?scope/pkg'):
            manifest = {'dependencies': {name: '1.0.0'}}
            lock = {'lockfileVersion': 3, 'packages': {
                '': {'dependencies': manifest['dependencies']},
                'node_modules/' + name: {'version': '1.0.0',
                    'resolved': f'https://registry.npmjs.org/{name}/-/{name.split("/")[-1]}-1.0.0.tgz'},
            }}
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, 'package path'):
                verified_runtime.check_lock(lock, manifest)


def divergence_of(value):
    return next(item for item in value['cases'] if item['comparison'] == 'intentional-divergence')


class SourceConsistencyTests(unittest.TestCase):
    """cases.cjs plus recorded poses reproduce the committed fixture exactly (no upstream code)."""

    def source(self):
        return host_probe.run(None, None, 'source')

    def test_source_reproduces_committed_fixture_bytes(self):
        value, source = fixture(), self.source()
        self.assertEqual(len(source['cases']), len(value['cases']))
        self.assertTrue(any(item['id'] == 'S1-grid' for item in source['cases']))
        padding = next(item for item in source['cases'] if item['id'] == 'S7-padding')
        self.assertEqual(padding['ergogenConfig']['points']['zones']['m']['rows']['r1']['padding'], 22)
        self.assertEqual(padding['boardStudioMatrices'][0]['rowLayout'][2]['padding'], 22)
        rebuilt = generate.assemble(source, [generate.recorded_points(item) for item in value['cases']])
        self.assertEqual(generate.render(rebuilt), TEXT)

    def test_source_edit_without_regeneration_is_detected(self):
        read_bytes = Path.read_bytes
        def edited(path):
            data = read_bytes(path)
            return data.replace(b"r1: { padding: 22 }", b"r1: { padding: 23 }", 1) if path == host_probe.CASES else data
        with mock.patch.object(Path, 'read_bytes', edited):
            source = self.source()
        rebuilt = generate.assemble(source, [generate.recorded_points(item) for item in fixture()['cases']])
        self.assertNotEqual(generate.render(rebuilt), TEXT)

    def test_source_errors_fail_closed(self):
        read_bytes = Path.read_bytes
        with mock.patch.object(Path, 'read_bytes', lambda path: b"throw Error('controlled cases failure');"
                               if path == host_probe.CASES else read_bytes(path)):
            with self.assertRaisesRegex(RuntimeError, 'controlled cases failure'):
                self.source()


class UpstreamTests(unittest.TestCase):
    """Opt-in: the real pinned parser through the real CLI."""

    @classmethod
    def setUpClass(cls):
        cls.checkout = os.environ['ERGOGEN_CHECKOUT']
        cls.cache = os.environ.get('ERGOGEN_NPM_CACHE', str(generate.NPM_CACHE))

    def main(self, *args):
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as stderr:
            status = generate.main(['--cache', self.checkout, '--npm-cache', self.cache, *args])
        return status, stderr.getvalue()

    def test_check_generate_and_mismatch(self):
        self.assertEqual(self.main('--check')[0], 0)
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory, 'fixture.json')
            self.assertEqual(self.main('--output', str(output))[0], 0)
            self.assertEqual(output.read_text(encoding='utf-8'), TEXT)
            corrupt = TEXT.replace('"x": 10,', '"x": 10.5,', 1)
            output.write_text(corrupt, encoding='utf-8')
            status, stderr = self.main('--output', str(output), '--check')
            self.assertEqual(status, 1)
            self.assertIn('Fixture differs', stderr)
            self.assertEqual(output.read_text(encoding='utf-8'), corrupt)

    def test_untracked_content_and_missing_archives_fail_before_browser(self):
        probe = Path(self.checkout, f'boardstudio-parity-probe-{os.getpid()}.txt')
        probe.write_text('untracked provenance probe\n')
        try:
            status, stderr = self.main('--check')
        finally:
            probe.unlink()
        self.assertEqual(status, 1)
        self.assertRegex(stderr, '(?i)modifications|untracked')
        with tempfile.TemporaryDirectory() as empty, \
                mock.patch.object(host_probe, 'serve', side_effect=AssertionError('browser served')):
            with contextlib.redirect_stderr(io.StringIO()) as stderr:
                status = generate.main(['--cache', self.checkout, '--npm-cache', empty, '--check'])
        self.assertEqual(status, 1)
        self.assertIn('No such file', stderr.getvalue())


SUITES = {
    '--hermetic': (GeneratorContractTests, HostBoundaryTests, VerifiedRuntimeTests, LockValidationTests),
    '--source': (SourceConsistencyTests,),
    '--upstream': (UpstreamTests,),
}

if __name__ == '__main__':
    if len(sys.argv) == 2 and sys.argv[1] in SUITES:
        loader = unittest.TestLoader()
        suite = unittest.TestSuite(loader.loadTestsFromTestCase(case) for case in SUITES[sys.argv[1]])
        expected = suite.countTestCases()
        result = unittest.TextTestRunner(verbosity=2).run(suite)
        sys.exit(0 if result.wasSuccessful() and not result.skipped and result.testsRun == expected else 1)
    sys.exit('usage: test_generate.py --hermetic | --source | --upstream')

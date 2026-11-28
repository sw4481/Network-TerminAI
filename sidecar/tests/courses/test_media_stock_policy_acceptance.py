"""Narrow macOS stock-executable trust, never an encoder fallback."""
import hashlib
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from ccie_sidecar.courses import media


@unittest.skipUnless(__import__('sys').platform == 'darwin', 'macOS platform trust')
class StockPolicy(unittest.TestCase):
    def test_user_executable_disguised_as_stock_is_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            fake = root / 'say'
            fake.write_bytes(b'not a system tool')
            fake.chmod(0o500)
            work = root / 'work'
            work.mkdir(mode=0o700)
            with self.assertRaises(ValueError):
                media._snapshot_tools({'say': {'path': str(fake), 'sha256': hashlib.sha256(fake.read_bytes()).hexdigest()}}, work)

    def test_system_tool_requires_root_even_when_current_uid_matches(self):
        tool = {'path': '/usr/bin/say', 'sha256': hashlib.sha256(Path('/usr/bin/say').read_bytes()).hexdigest()}
        original = os.fstat
        def not_root(fd):
            info = original(fd)
            values = list(info)
            values[4] = os.geteuid() or 501
            return os.stat_result(values)
        with patch.object(media.os, 'fstat', side_effect=not_root):
            with self.assertRaises(ValueError):
                media._verify_stock_tool('say', tool)

    def test_encoder_swap_never_selects_original_or_falls_back(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / 'ffmpeg'
            source.write_bytes(b'approved encoder bytes')
            source.chmod(0o500)
            work = root / 'work'
            work.mkdir(mode=0o700)
            tools = {'ffmpeg': {'path': str(source), 'sha256': hashlib.sha256(source.read_bytes()).hexdigest()}}
            pinned = media._snapshot_tools(tools, work)
            source.chmod(0o700)
            source.write_bytes(b'replacement encoder')
            self.assertNotEqual(pinned['ffmpeg']['path'], str(source))
            self.assertEqual(Path(pinned['ffmpeg']['path']).read_bytes(), b'approved encoder bytes')
            with self.assertRaises(ValueError):
                media._snapshot_tools({'ffmpeg': {'path': str(source), 'sha256': '0' * 64}}, work)

    def test_dispatch_path_swap_stays_pinned_and_encoder_error_has_no_fallback(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            tools = {}
            for name in ('say', 'afconvert', 'ffmpeg', 'font'):
                path = Path('/usr/bin') / name if name in {'say', 'afconvert'} else root / name
                if name not in {'say', 'afconvert'}:
                    path.write_bytes(name.encode())
                    path.chmod(0o500)
                tools[name] = {'path': str(path), 'sha256': hashlib.sha256(path.read_bytes()).hexdigest()}
            calls = []
            def swap_and_fail(argv, cwd, timeout):
                calls.append(argv[0])
                original = root / 'ffmpeg'
                original.unlink()
                original.write_bytes(b'replacement')
                self.assertNotEqual(argv[0], str(original))
                self.assertEqual(Path(argv[0]).read_bytes(), b'ffmpeg')
                self.assertIn('fontfile=.tools/font:', argv[argv.index('-vf') + 1])
                raise ValueError('encoder failed; no fallback permitted')
            with self.assertRaisesRegex(ValueError, 'encoder failed'):
                media.render_selected(True, True, [{'title': 'VLAN', 'body': 'Broadcast domains', 'narration': 'VLANs separate broadcast domains.'}],
                                      {'tools': tools, 'voice': 'Samantha', 'license_acknowledged': True}, root / 'work', lambda: True, swap_and_fail)
            self.assertEqual(len(calls), 1)

    def test_stock_exact_paths_are_explicit_not_snapshots(self):
        tool = {'path': '/usr/bin/say', 'sha256': hashlib.sha256(Path('/usr/bin/say').read_bytes()).hexdigest()}
        with tempfile.TemporaryDirectory() as temp:
            pinned = media._snapshot_tools({'say': tool}, Path(temp))
            self.assertEqual(pinned['say'], tool)
            self.assertFalse((Path(temp) / '.tools' / 'say').exists())


if __name__ == '__main__':
    unittest.main()

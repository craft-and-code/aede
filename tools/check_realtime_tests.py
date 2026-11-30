import importlib.util
import pathlib
import unittest

spec = importlib.util.spec_from_file_location('realtime', pathlib.Path(__file__).with_name('check-realtime.py'))
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)

class RealtimeTests(unittest.TestCase):
    def test_direct_allocation_blocking_and_io_are_refused(self):
        for expression in ['vec![1; 8]', 'data.to_vec()', 'mutex.lock()', 'thread::sleep(delay)', 'fs::read(path)', 'println!("audio")']:
            with self.subTest(expression=expression):
                self.assertTrue(checker.inspect('fn callback() {' + expression + ';}', ['callback']))

    def test_comments_strings_and_control_plane_setup_are_not_callbacks(self):
        source = 'fn setup() { vec![1]; } fn callback() { /* mutex.lock() */ let name = "thread::sleep()"; output.fill(0); }'
        self.assertEqual(checker.inspect(source, ['callback']), [])
        with self.assertRaises(ValueError):
            checker.inspect(source, ['missing_callback'])

if __name__ == '__main__':
    unittest.main()

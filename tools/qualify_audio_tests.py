import importlib.util
import json
import pathlib
import sys
import tempfile
import unittest
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('qualify',pathlib.Path(__file__).with_name('qualify-audio.py'))
qualify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qualify)

class QualificationTests(unittest.TestCase):
    def test_slow_software_processing_fails_an_explicit_budget_without_claiming_hardware_deadlines(self):
        row = {'decodeMs':100,'dspMs':900,'queueConversionMs':20,'finishMs':10,'audioMs':1000}
        result = qualify.throughput({'results':[row]},1.)
        self.assertFalse(result['configuredBudgetPassed'])
        self.assertEqual(result['casesAtOrAboveAudioDuration'],1)
        self.assertFalse(result['hardwareDeadlineQualified'])
        self.assertIsNone(qualify.throughput({'results':row})['configuredBudgetPassed'])

    def test_platform_cpu_clock_and_process_observation_never_invent_latency(self):
        self.assertAlmostEqual(qualify.cpu_seconds('2:03.45'),123.45)
        self.assertEqual(qualify.cpu_seconds('01:02:03'),3723)
        self.assertEqual(qualify.cpu_seconds('1-02:03:04'),93784)
        with self.assertRaises(ValueError):
            qualify.cpu_seconds('unknown')
        if sys.platform in ('darwin','linux'):
            from types import SimpleNamespace
            sample = SimpleNamespace(stdout='0:01.00 4096 Mon Nov 30 12:00:00 2026')
            with patch.object(qualify.subprocess,'run',return_value=sample):
                report = qualify.observe([1234],1)
            self.assertGreater(report['peakSampledRssBytes'],0)
            self.assertIsNone(report['acousticLatencyMs'])

    def test_exact_child_report_does_not_count_build_or_background_workers(self):
        value = qualify.run(pathlib.Path(sys.executable),['-c','print("{\\"ok\\":true}")'])
        self.assertEqual(value['experiment'],{'ok':True})
        self.assertGreater(value['process']['wallMs'],0)
        self.assertIsNone(value['process']['acousticLatencyMs'])

    def test_reference_checks_require_real_values_and_preserve_file_hashes(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary)
            (root/'reference.wav').write_bytes(b'synthetic test-only file')
            case = {'file':'reference.wav','integratedLufs':-23.,'truePeakDbtp':-6.}
            with patch.object(qualify,'run',return_value={'experiment':{'integratedLufs':-23.05,'truePeakDbtp':-6.3}}):
                result = qualify.evaluate([case],pathlib.Path('unused'),root)
                self.assertTrue(result[0]['passed'])
                self.assertEqual(len(result[0]['sha256']),64)
            with patch.object(qualify,'run',return_value={'experiment':{'integratedLufs':-23.,'truePeakDbtp':None}}):
                self.assertFalse(qualify.evaluate([case],pathlib.Path('unused'),root)[0]['passed'])
            with self.assertRaises(ValueError):
                qualify.evaluate([{'file':'../outside.wav','integratedLufs':-23}],pathlib.Path('unused'),root)

class EnduranceTests(unittest.TestCase):
    def test_endurance_observes_one_child_and_bounds_warm_rss_without_retaining_samples(self):
        from types import SimpleNamespace
        def child(_binary, arguments, timeout, progress):
            self.assertEqual(arguments,['--endurance','32'])
            for _ in range(3): progress(1234)
            return {'experiment':{'stableFormatsFramesAndPcm':True,'fingerprintScope':'final_device_words'}}
        readings = [SimpleNamespace(stdout=f'{rss} Mon Nov 30 12:00:00 2026') for rss in [1000,2000,3100]]
        with patch.object(qualify,'run',side_effect=child), patch.object(qualify.time,'monotonic',side_effect=[0,0,31,32]), patch.object(qualify.subprocess,'run',side_effect=readings):
            result = qualify.endurance(pathlib.Path('unused'),32,maximum_rss_growth=1024*1000)
        self.assertEqual(result['state'],'completed')
        self.assertEqual(result['resources']['samples'],3)
        self.assertEqual(result['resources']['warmBaselineRssBytes'],2000*1024)
        self.assertFalse(result['resources']['rssGrowthBudgetPassed'])
        self.assertNotIn('pid',result)
        self.assertIsNone(result['acousticLatencyMs'])

    def test_interrupted_endurance_preserves_a_checkpoint_and_never_overwrites_an_existing_report(self):
        with tempfile.TemporaryDirectory() as temporary:
            checkpoint = pathlib.Path(temporary)/'progress.json'
            with patch.object(qualify,'run',side_effect=RuntimeError('test interruption')):
                with self.assertRaises(RuntimeError): qualify.endurance(pathlib.Path('unused'),1,checkpoint)
            self.assertEqual(json.loads(checkpoint.read_text())['state'],'interrupted_or_failed')
            previous = checkpoint.read_bytes()
            with self.assertRaises(FileExistsError): qualify.endurance(pathlib.Path('unused'),1,checkpoint)
            self.assertEqual(checkpoint.read_bytes(),previous)

    def test_endurance_refuses_old_binaries_that_do_not_fingerprint_final_words(self):
        with tempfile.TemporaryDirectory() as temporary:
            checkpoint = pathlib.Path(temporary)/'progress.json'
            old = {'experiment':{'stableFormatsFramesAndPcm':True}}
            with patch.object(qualify,'run',return_value=old):
                with self.assertRaisesRegex(ValueError,'final device words'):
                    qualify.endurance(pathlib.Path('unused'),1,checkpoint)
            self.assertEqual(json.loads(checkpoint.read_text())['state'],'interrupted_or_failed')

if __name__ == '__main__':
    unittest.main()

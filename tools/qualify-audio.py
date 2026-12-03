#!/usr/bin/env python3
"""Silent release-benchmark runner with exact-child CPU/RSS and optional bounded load.

Official EBU audio is deliberately neither downloaded nor redistributed. Supply a
local manifest for those files. No device, catalogue or playback command is used.
"""
import argparse
import hashlib
import json
import math
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import time

def cpu_seconds(value):
    match = re.fullmatch(r'(?:(\d+)-)?(?:(\d+):)?(\d+):(\d+(?:\.\d+)?)', value)
    if not match:
        raise ValueError('unsupported process CPU clock')
    days, hours, minutes, seconds = match.groups()
    return int(days or 0)*86400+int(hours or 0)*3600+int(minutes)*60+float(seconds)

def observe(pids, seconds):
    if not pids or len(set(pids)) != len(pids) or any(pid <= 0 for pid in pids) or not 1 <= seconds <= 1800:
        raise ValueError('observation requires unique positive process IDs and 1–1800 seconds')
    if sys.platform not in ('darwin','linux'):
        raise ValueError('process observation currently supports macOS/Linux; no Windows metrics are invented')
    def sample(pid):
        command = ['ps','-p',str(pid),'-o','time=','-o','rss=','-o','lstart=']
        value = subprocess.run(command,capture_output=True,text=True,timeout=3,check=True).stdout.split()
        if len(value) < 3:
            raise ValueError('process disappeared during observation')
        return cpu_seconds(value[0]),int(value[1])*1024,' '.join(value[2:])
    initial = {pid:sample(pid) for pid in pids}
    peak = sum(s[1] for s in initial.values())
    begin = time.monotonic()
    samples = 1
    while True:
        time.sleep(min(0.25,max(0,seconds-(time.monotonic()-begin))))
        latest = {pid:sample(pid) for pid in pids}
        if any(latest[pid][2] != initial[pid][2] or latest[pid][0] < initial[pid][0] for pid in pids):
            raise ValueError('observed process was replaced or its CPU counter reset')
        peak = max(peak,sum(s[1] for s in latest.values()))
        samples += 1
        if time.monotonic()-begin >= seconds:
            break
    elapsed = time.monotonic()-begin
    cpu = sum(latest[pid][0]-initial[pid][0] for pid in pids)
    return {'version':1,'scope':'selected_processes_including_ui_decoding_and_workers','elapsedMs':elapsed*1000,
            'cpuMs':cpu*1000,'cpuPercentOfOneCore':cpu/elapsed*100,'peakSampledRssBytes':peak,
            'samples':samples,'processCount':len(pids),'sampleIntervalMs':250,'acousticLatencyMs':None}

def run(binary, arguments, timeout=90, progress=None):
    begin = time.monotonic()
    with tempfile.TemporaryFile() as output, tempfile.TemporaryFile() as errors:
        process = subprocess.Popen([str(binary), *arguments], stdout=output, stderr=errors)
        usage = None
        try:
            if hasattr(os, 'wait4'):
                while True:
                    pid, status, usage = os.wait4(process.pid, os.WNOHANG)
                    if pid:
                        process.returncode = os.waitstatus_to_exitcode(status)
                        break
                    if time.monotonic() - begin > timeout:
                        raise subprocess.TimeoutExpired(arguments, timeout)
                    if progress is not None:
                        progress(process.pid)
                    time.sleep(0.02)
            else:
                process.wait(timeout=timeout)
        finally:
            if process.returncode is None:
                process.kill()
                process.wait()
        errors.seek(0)
        if process.returncode:
            raise RuntimeError(errors.read(8192).decode(errors='replace'))
        output.seek(0)
        payload = output.read(16 * 1024 * 1024 + 1)
        if len(payload) > 16 * 1024 * 1024:
            raise ValueError('benchmark report exceeds limit')
        report = json.loads(payload)
    wall = (time.monotonic() - begin) * 1000
    cpu = (usage.ru_utime + usage.ru_stime) * 1000 if usage else None
    rss = usage.ru_maxrss * (1 if sys.platform == 'darwin' else 1024) if usage else None
    return {'experiment': report, 'process': {'wallMs': wall, 'cpuMs': cpu, 'peakRssBytes': rss,
            'scope': 'exact_benchmark_child_including_fixture_and_report', 'acousticLatencyMs': None}}

def endurance(binary, seconds, checkpoint=None, maximum_rss_growth=64*1024*1024):
    if not 1 <= seconds <= 86400 or maximum_rss_growth < 0:
        raise ValueError('endurance requires 1–86400 seconds and a nonnegative RSS growth budget')
    if sys.platform not in ('darwin', 'linux'):
        raise ValueError('endurance resource sampling currently supports macOS/Linux')
    begin = time.monotonic()
    sampled_at = -1.
    identity = None
    resources = {'samples':0, 'peakSampledRssBytes':0, 'firstRssBytes':None, 'lastRssBytes':None,
                 'warmupSeconds':30, 'warmSamples':0, 'warmBaselineRssBytes':None, 'warmPeakRssBytes':None,
                 'maximumRssGrowthBytes':maximum_rss_growth, 'rssGrowthBudgetPassed':None}
    state = {'version':1, 'state':'running', 'scope':'one_silent_software_child',
             'requestedSeconds':seconds, 'resources':resources, 'acousticLatencyMs':None}
    def save():
        if checkpoint is None: return
        # Replace only the explicitly reserved checkpoint, never truncate a reader's current report.
        with tempfile.NamedTemporaryFile(mode='w', dir=checkpoint.parent, prefix='.audio-endurance-', delete=False) as target:
            path = pathlib.Path(target.name)
            try:
                json.dump(state, target, allow_nan=False, indent=2)
                target.write('\n')
                target.flush()
                os.fsync(target.fileno())
                os.replace(path, checkpoint)
            finally:
                path.unlink(missing_ok=True)
    if checkpoint is not None:
        with checkpoint.open('x') as reserved:
            reserved.write(json.dumps(state, allow_nan=False)+'\n')
    def sample(pid):
        nonlocal sampled_at, identity
        elapsed = time.monotonic()-begin
        if sampled_at >= 0 and elapsed-sampled_at < 1: return
        value = subprocess.run(['ps','-p',str(pid),'-o','rss=','-o','lstart='], capture_output=True, text=True, timeout=3, check=True).stdout.split()
        if len(value) < 2: raise ValueError('endurance process disappeared')
        stamp = ' '.join(value[1:])
        if identity is not None and stamp != identity: raise ValueError('endurance process was replaced')
        identity = stamp
        rss = int(value[0])*1024
        resources['samples'] += 1
        resources['peakSampledRssBytes'] = max(resources['peakSampledRssBytes'],rss)
        if resources['firstRssBytes'] is None: resources['firstRssBytes'] = rss
        resources['lastRssBytes'] = rss
        if elapsed >= resources['warmupSeconds']:
            if resources['warmBaselineRssBytes'] is None: resources['warmBaselineRssBytes'] = rss
            resources['warmPeakRssBytes'] = max(resources['warmPeakRssBytes'] or 0,rss)
            resources['warmSamples'] += 1
            if resources['warmSamples'] >= 2:
                resources['rssGrowthBudgetPassed'] = resources['warmPeakRssBytes']-resources['warmBaselineRssBytes'] <= maximum_rss_growth
        state['elapsedMs'] = elapsed*1000
        sampled_at = elapsed
        save()
    try:
        result = run(binary,['--endurance',str(seconds)],timeout=seconds+90,progress=sample)
        if result['experiment'].get('fingerprintScope') != 'final_device_words':
            raise ValueError('endurance binary does not verify final device words; rebuild qualify_chain')
        state.update(result)
        state['elapsedMs'] = result.get('process',{}).get('wallMs',state.get('elapsedMs',0))
        state['state'] = 'completed'
        save()
        return state
    except BaseException:
        state['state'] = 'interrupted_or_failed'
        state['elapsedMs'] = (time.monotonic()-begin)*1000
        save()
        raise

def digest(path):
    value = hashlib.sha256()
    with path.open('rb') as source:
        for block in iter(lambda:source.read(1024*1024),b''):
            value.update(block)
    return value.hexdigest()

def throughput(experiment, budget=None):
    rows = experiment['results']
    if not isinstance(rows,list): rows = [rows]
    ratios = [(row['decodeMs']+row['dspMs']+row['queueConversionMs']+row['finishMs'])/row['audioMs'] for row in rows]
    maximum = max(ratios)
    return {'scope':'aggregate_software_processing_excluding_open_and_fixture',
            'maximumProcessingAudioRatio':maximum,'casesAtOrAboveAudioDuration':sum(r>=1 for r in ratios),
            'configuredMaximumRatio':budget,'configuredBudgetPassed':maximum<=budget if budget is not None else None,
            'hardwareDeadlineQualified':False}

def evaluate(cases, binary, root):
    if not cases or len(cases) > 100:
        raise ValueError('reference manifest needs 1–100 cases')
    results = []
    for case in cases:
        if not isinstance(case, dict) or set(case) - {'file', 'integratedLufs', 'truePeakDbtp', 'toleranceLu', 'underReadDb', 'overReadDb'}:
            raise ValueError('invalid reference case')
        path = (root / case['file']).resolve()
        if not path.is_relative_to(root.resolve()) or not path.is_file() or path.stat().st_size > 256 * 1024 * 1024:
            raise ValueError('reference file must be a bounded regular file inside the manifest folder')
        before = digest(path)
        observed = run(binary, ['--meter', str(path)])['experiment']
        checks = []
        for field, low_key, high_key, default in [('integratedLufs','toleranceLu','toleranceLu',0.1),('truePeakDbtp','underReadDb','overReadDb',0.4)]:
            if field not in case:
                continue
            target, actual = case[field], observed.get(field)
            low, high = case.get(low_key, default), case.get(high_key, 0.2 if field == 'truePeakDbtp' else default)
            if any(not isinstance(n, (float,int)) or isinstance(n,bool) or not math.isfinite(n) for n in [target,low,high]) or not 0 < low <= 1 or not 0 < high <= 1:
                raise ValueError('invalid reference target/tolerance')
            checks.append(actual is not None and math.isfinite(actual) and target-low <= actual <= target+high)
        if not checks:
            raise ValueError('reference case has no expected measure')
        after = digest(path)
        results.append({'file':case['file'],'sha256':before,'observed':observed,'passed':all(checks) and before==after})
    return results

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary',type=pathlib.Path)
    parser.add_argument('--endurance-seconds',type=int)
    parser.add_argument('--checkpoint',type=pathlib.Path)
    parser.add_argument('--max-rss-growth-mib',type=int,default=64)
    parser.add_argument('--observe-pid',type=int,action='append')
    parser.add_argument('--seconds',type=int,default=30)
    parser.add_argument('--max-realtime-ratio',type=float)
    parser.add_argument('--input',type=pathlib.Path)
    parser.add_argument('--stress',action='store_true')
    parser.add_argument('--ebu-manifest',type=pathlib.Path)
    parser.add_argument('--output',type=pathlib.Path)
    args = parser.parse_args()
    if args.max_realtime_ratio is not None and (not math.isfinite(args.max_realtime_ratio) or args.max_realtime_ratio <= 0):
        parser.error('the processing/audio budget must be positive and finite')
    if args.endurance_seconds is not None and (args.observe_pid or args.input or args.ebu_manifest):
        parser.error('endurance uses the synthetic matrix, separately from file/reference/process observation')
    if args.checkpoint and args.endurance_seconds is None:
        parser.error('--checkpoint requires --endurance-seconds')
    if args.checkpoint and args.output and args.checkpoint.resolve() == args.output.resolve():
        parser.error('checkpoint and final output require distinct paths')
    if args.observe_pid:
        if args.binary or args.input or args.stress or args.ebu_manifest or args.max_realtime_ratio is not None:
            parser.error('process observation is separate from the synthetic experiment')
        report = observe(args.observe_pid,args.seconds)
        text = json.dumps(report,indent=2,allow_nan=False)+'\n'
        if args.output:
            with args.output.open('x') as output: output.write(text)
        else: print(text,end='')
        return 0
    if not args.binary:
        parser.error('--binary is required for a software experiment')
    workers = []
    with tempfile.TemporaryDirectory(prefix='aede-audio-load-') as temporary:
        try:
            if args.stress:
                code = 'import hashlib,pathlib,sys\np=pathlib.Path(sys.argv[1]); data=bytes(range(256))*32768\nwhile True:\n p.write_bytes(data); hashlib.sha256(p.read_bytes()).digest()'
                for n in range(2):
                    workers.append(subprocess.Popen([sys.executable,'-c',code,str(pathlib.Path(temporary)/str(n))],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL))
            if args.endurance_seconds is not None:
                report = endurance(args.binary.resolve(),args.endurance_seconds,args.checkpoint,args.max_rss_growth_mib*1024*1024)
                ratio = report['experiment']['maximumProcessingAudioRatio']
                report['throughput'] = {'maximumProcessingAudioRatio':ratio,
                    'configuredMaximumRatio':args.max_realtime_ratio,
                    'configuredBudgetPassed':ratio<=args.max_realtime_ratio if args.max_realtime_ratio is not None else None,
                    'hardwareDeadlineQualified':False}
            else:
                report = run(args.binary.resolve(), ['--input',str(args.input.resolve())] if args.input else ['--matrix'])
                report['throughput'] = throughput(report['experiment'],args.max_realtime_ratio)
            report['load'] = 'two_synthetic_cpu_memory_file_workers' if args.stress else 'none'
            if args.ebu_manifest:
                document = json.loads(args.ebu_manifest.read_text())
                if document.get('version') != 1 or set(document) != {'version','cases'}:
                    raise ValueError('invalid reference manifest')
                report['ebuReferences'] = evaluate(document['cases'],args.binary.resolve(),args.ebu_manifest.parent)
        finally:
            for worker in workers:
                worker.terminate()
            for worker in workers:
                try: worker.wait(timeout=3)
                except subprocess.TimeoutExpired: worker.kill(); worker.wait()
    text = json.dumps(report,indent=2,allow_nan=False)+'\n'
    if args.output:
        with args.output.open('x') as output: output.write(text)
    else:
        print(text,end='')
    return int(any(not item['passed'] for item in report.get('ebuReferences',[])) or report['throughput']['configuredBudgetPassed'] is False or report.get('resources',{}).get('rssGrowthBudgetPassed') is False)

if __name__ == '__main__':
    raise SystemExit(main())

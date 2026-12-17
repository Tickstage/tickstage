"""Measure Mist's noon effect on a running isolated bench with two real clients.

Run after loading StageLoadProbe and the verified StudioFxPlayer effects and
resource pack. Pass the exported noon effect ID and a new output directory.
"""
import argparse
import csv
import json
import math
import statistics
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
BENCH = ROOT / 'acceptance/bench/bench.sh'
SERVER = ROOT / 'out/acceptance/bench/run/paper-12111'
ORDERS = ((0, 1, 4, 8), (8, 4, 1, 0), (4, 0, 8, 1))


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def call(*args):
    cmd = subprocess.run([BENCH, 'mct', *args], capture_output=True, text=True, timeout=45)
    require(cmd.returncode == 0, cmd.stderr[-1000:])
    doc = json.loads(cmd.stdout)
    require(doc['success'] and doc['data'].get('success', True), 'mct failed')
    return doc['data'].get('data', doc['data'])


def summarize(rows, samples, width):
    require(len(rows) == 1200, 'expected 1200 tick samples')
    start = int(rows[0]['serverTick'])
    first_wave = int(rows[0]['wave'])
    # Noon lasts 48 ticks. The probe leaves six idle ticks between waves
    # and stops every third wave halfway through the animation.
    for i, row in enumerate(rows):
        require(int(row['tick']) == i and int(row['serverTick']) == start+i, 'missing tick')
        require(int(row['players']) == 2, 'expected two players throughout')
        wave, phase = divmod(i, 54)
        cancel = (first_wave + wave) % 3 == 0
        require(int(row['wave']) == first_wave + wave and row['cancelled'] == str(cancel).lower(),
                f'invalid wave or cancellation at tick {i}')
        expected = width if phase < (24 if cancel else 48) else 0
        require(int(row['running']) == expected and int(row['displays']) == expected * 24,
                f'unexpected playback or residue at tick {i}')
    mspt = sorted(float(r['mspt']) for r in rows)
    fps = [s['rendererFps'] for s in samples]
    require(len(fps) >= 10, 'not enough renderer samples')
    require(all(math.isfinite(x) and x >= 0 for x in mspt+fps), 'invalid timing sample')
    return dict(clients=2, requested=width, concurrent=max(int(r['running']) for r in rows),
                ticks=len(rows), peakDisplays=max(int(r['displays']) for r in rows),
                medianMspt=statistics.median(mspt), p95Mspt=mspt[math.ceil(.95*len(mspt))-1],
                over50Ms=sum(x > 50 for x in mspt), observerMedianFps=statistics.median(fps),
                observerSamples=len(fps))


def run(effect, out, name, width):
    target = SERVER / 'plugins/StageLoadProbe' / (name+'.csv')
    require(not target.exists(), 'previous run present, use a fresh bench')
    reply = call('server', 'exec', f'tsload {name} {effect} {width} 1200')
    require(f'BEGIN {name}.csv ' in str(reply['output']), str(reply['output']))
    begin = time.monotonic()
    samples = []
    log = SERVER / 'logs/latest.log'
    while True:
        text = log.read_text(errors='replace')
        require(f'FAILED {name}.csv' not in text, 'load probe aborted')
        if target.exists() and f'COMPLETE {name}.csv zero residue' in text:
            break
        require(time.monotonic()-begin < 140, 'probe timeout')
        time.sleep(1.8)
        status = call('record', 'status')
        require(status['state'] != 'recording', 'stop recording before sampling')
        elapsed = time.monotonic()-begin
        if elapsed >= 5.4 and not target.exists():
            samples.append(dict(seconds=elapsed, rendererFps=status['rendererFps']))
    (out / target.name).write_bytes(target.read_bytes())
    (out / (name+'.fps.json')).write_text(json.dumps(samples))
    with target.open() as file:
        return summarize(list(csv.DictReader(file)), samples, width)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('effect')
    parser.add_argument('out', type=Path)
    args = parser.parse_args()
    args.out.mkdir()
    for i, order in enumerate(ORDERS):
        for width in order:
            name = f'steady-{i}-{width}'
            print(name, json.dumps(run(args.effect, args.out, name, width)), flush=True)


if __name__ == '__main__':
    main()

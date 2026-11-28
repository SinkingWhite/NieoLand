"""Real desktop regression: media becomes available while the panel is open.

Uses a real Windows SMTC fixture and LRCLIB lyrics, with an isolated profile.
Captures every sampled desktop frame; timestamps describe capture, not presents.
"""
import argparse
import ctypes as c
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import subprocess
import tempfile
import time

import numpy as np
import psutil
from PIL import Image, ImageDraw


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--exe', type=Path, required=True)
    parser.add_argument('--fixture', type=Path, required=True)
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    capture = runpy.run_path(str(Path(__file__).with_name('qa-frames.py')))
    ui = runpy.run_path(str(Path(__file__).with_name('qa-ui.py')))
    base = runpy.run_path(str(Path(__file__).with_name('capture-ui.py')))
    user = ui['USER']
    original = base['w'].POINT()
    user.GetCursorPos(c.byref(original))
    root, work = ui['make_backdrop']('gradient')
    center = round(work[0] + (work[2] - work[0]) * .35)
    surface = (center, work[1] + 16)
    away = (work[2] - 100, work[1] + 700)
    region = (center - 370, work[1], center + 370, work[1] + 490)
    grabber = capture['Grabber'](region)
    background = np.frombuffer(grabber.grab(), dtype=np.uint8).reshape(490,740,4).copy()
    report = {'exe': str(args.exe.resolve()),
              'sha256': hashlib.sha256(args.exe.read_bytes()).hexdigest(),
              'region': region, 'phases': {}}
    player = app = None
    frames = []

    def pump(seconds):
        until = time.perf_counter() + seconds
        while time.perf_counter() < until:
            root.update()
            time.sleep(.005)

    def record(name, events, duration=1.4):
        samples = []
        start = time.perf_counter()
        pending = iter(events)
        event = next(pending, None)
        while time.perf_counter() - start < duration:
            stamp = time.perf_counter() - start
            if event and stamp >= event[0]:
                base['move'](*event[1])
                event = next(pending, None)
            begin = time.perf_counter()
            raw = grabber.grab()
            end = time.perf_counter()
            samples.append({'ms': (begin-start)*1000, 'capture_ms': (end-begin)*1000,
                            'window': base['rectangle'](handle)})
            frames.append((name, len(samples)-1, raw))
            root.update()
            time.sleep(.003)
        report['phases'][name] = samples

    try:
        with tempfile.TemporaryDirectory(prefix='NieoLand-lyrics-morph-') as profile:
            data = Path(profile)/'NieoLand'
            data.mkdir()
            (data/'config.json').write_text(json.dumps({'island': {
                'edge': 'top', 'pos': .35, 'theme': 'dark', 'expand_mode': 'hover',
                'hover_expand_ms': 0, 'collapse_delay_ms': 0, 'compact_view': 'clock',
            }, 'media': {'auto_show': True, 'lyrics': True}}), encoding='utf-8')
            env = {k:v for k,v in os.environ.items() if not k.startswith(('NIEOLAND_TRACE_', 'WISLAND_TRACE_'))}
            env.update(LOCALAPPDATA=profile, NIEOLAND_DATA_DIR=str(Path(profile) / "NieoLand"), NIEOLAND_TRACE_HOVER='1')
            with (args.out/'trace.log').open('wb') as log:
                app = subprocess.Popen([str(args.exe.resolve()), '--eframe-resident'],
                                       env=env, stderr=log, creationflags=subprocess.CREATE_NO_WINDOW)
                deadline = time.monotonic()+20
                handle = None
                while time.monotonic()<deadline:
                    found = base['windows']('nieoland', app.pid)
                    if found:
                        handle = found[0][0]
                        break
                    pump(.02)
                if handle is None:
                    raise RuntimeError('No resident window')
                user.SetWindowPos(handle, base['w'].HWND(-1), 0, 0, 0, 0, 0x13)
                base['move'](*away)
                pump(.5)
                record('first-hover', [(0, surface)], .8)
                player = subprocess.Popen([str(args.fixture.resolve()), '--seconds', '120', '--lyrics'],
                                          stdout=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW)
                pump(12)
                probe = subprocess.run([str(args.fixture.resolve()), '--lyrics', '--probe'],
                                       capture_output=True, creationflags=subprocess.CREATE_NO_WINDOW)
                report['smtc_probe'] = {'code': probe.returncode, 'stdout': probe.stdout.decode(errors='replace')}
                if probe.returncode:
                    raise RuntimeError('Fixture is not the selected Windows media session')
                deadline = time.monotonic()+25
                while time.monotonic()<deadline:
                    trace = (args.out/'trace.log').read_text(errors='replace')
                    widths = re.findall(r'capsule-lyrics-ready width=([\d.]+)', trace)
                    if widths and float(widths[-1])>0:
                        report['lyric_measured_width'] = float(widths[-1])
                        break
                    pump(.1)
                if 'lyric_measured_width' not in report:
                    raise RuntimeError('No actual synced lyrics received; capture is not valid')
                base['move'](*surface)
                pump(.7)
                if base['rectangle'](handle)[3] - work[1] < 200:
                    raise RuntimeError('Panel must be expanded before collapse capture')
                record('media-arrived-expanded', [], .3)
                def media_pids():
                    return [p.pid for p in psutil.Process(app.pid).children()
                            if '--media' in p.cmdline()]
                report['media_pids_expanded'] = media_pids()
                record('collapse-after-media', [(0, away)], 4)
                for n in range(3):
                    record(f'expand-{n}', [(0, surface)], .8)
                    record(f'collapse-{n}', [(0, away)], .8)
                record('reverse-expand', [(0, surface), (.09, away)], .8)
                base['move'](*surface)
                pump(.6)
                record('reverse-collapse', [(0, away), (.09, surface)], .8)
                report['windows_expanded'] = ui['all_windows'](app.pid)
                process = psutil.Process(app.pid)
                report['expanded_ws'] = process.memory_info().rss
                # Real nav click; use current selected Home widths, not stale coordinates.
                nav = []
                for line in (args.out/'trace.log').read_text(errors='replace').splitlines():
                    if line.startswith('nieoland-nav msg '):
                        nav = line.split()
                if nav:
                    base['click'](int(nav[-3]), int(nav[-2]))
                    pump(.6)
                    record('page-msg', [], .3)
                    report['selected_tab'] = json.loads((data/'config.json').read_text(encoding='utf-8'))['island']['default_tab']
                record('collapse-page', [(0, away)], .8)
                cpu = process.cpu_times()
                start = time.perf_counter()
                pump(5)
                after = process.cpu_times()
                report['idle_cpu_one_core_percent'] = ((after.user+after.system)-(cpu.user+cpu.system))/(time.perf_counter()-start)*100
                report['collapsed_ws'] = process.memory_info().rss
                report['children_ws'] = [{'pid':p.pid, 'rss':p.memory_info().rss} for p in process.children()]
                report['media_pids_collapsed'] = media_pids()
                report['media_feed_survived'] = (len(report['media_pids_expanded']) == 1
                    and report['media_pids_expanded'] == report['media_pids_collapsed'])
    finally:
        for process in (app, player):
            if process and process.poll() is None:
                process.terminate()
                process.wait(timeout=10)
        base['move'](original.x, original.y)
        root.destroy()
        grabber.close()
    # Analyse after capture so PNG encoding / pixel scans cannot slow sampling.
    (args.out/'report.json').write_text(json.dumps(report,indent=2),encoding='utf-8')
    folder = args.out/'frames'
    folder.mkdir(exist_ok=True)
    selected = []
    for name, index, raw in frames:
        pixels = np.frombuffer(raw, dtype=np.uint8).reshape(490,740,4)
        # Gradient is >50 in all channels. Island fill is distinctly darker.
        dark = background[:,:,:3].mean(axis=2) - pixels[:,:,:3].mean(axis=2) > 12
        columns = np.flatnonzero(dark.sum(axis=0)>8)
        sample = report['phases'][name][index]
        sample['visible_width'] = int(columns[-1]-columns[0]+1) if columns.size else 0
        sample['bright_ink'] = int((pixels[:,:,:3].min(axis=2)>190).sum())
        im = Image.frombytes('RGB',(740,490),raw,'raw','BGRX')
        im.save(folder/f'{name}-{index:03d}.png')
        if name=='collapse-after-media' and index%8==0 and sample['ms']<900:
            selected.append((sample['ms'],im))
    sheet = Image.new('RGB',(740*4,270*((len(selected)+3)//4)), '#444')
    draw = ImageDraw.Draw(sheet)
    for n,(ms,im) in enumerate(selected):
        x=n%4*740;y=n//4*270
        sheet.paste(im.crop((0,0,740,245)),(x,y+25))
        draw.text((x+8,y+5),f'{ms:.1f} ms', fill='white')
    sheet.save(args.out/'collapse-sheet.jpg')
    for phase in report['phases'].values():
        gaps=np.diff([s['ms'] for s in phase])
        print('capture interval ms:', np.percentile(gaps,[50,90,99]).round(2).tolist())
    collapses = {name: samples for name, samples in report['phases'].items()
                 if name.startswith('collapse')}
    report['collapse_checks'] = {}
    for name, samples in collapses.items():
        widths = [s['visible_width'] for s in samples]
        report['collapse_checks'][name] = {
            'start_width': widths[0], 'end_width': widths[-1],
            'minimum_width': min(widths),
            'max_rewidening_px': int(max(np.diff(widths))),
            'direct_to_lyric_width': bool(min(widths) >= widths[-1]-2
                and max(np.diff(widths)) <= 2),
        }
    (args.out/'report.json').write_text(json.dumps(report,indent=2),encoding='utf-8')
    if (not report['media_feed_survived'] or report.get('selected_tab') != 'msg'
            or not all(s['direct_to_lyric_width'] for s in report['collapse_checks'].values())):
        raise RuntimeError('Lyrics morph regression; see report.json')


if __name__ == '__main__':
    main()

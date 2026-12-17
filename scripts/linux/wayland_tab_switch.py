import argparse
from itertools import groupby
from pathlib import Path
import signal
import subprocess


def switch_tabs(keys, lead_ms):
    args = ['wtype', '-s', str(lead_ms)]
    for key in keys:
        args.extend(['-M', 'ctrl', '-s', '65', '-k', key, '-s', '65', '-m', 'ctrl', '-s', '785'])
    subprocess.run(args, check=True, timeout=30)


def record(path, output):
    if path.exists():
        raise SystemExit(f'{path} already exists')
    switch_tabs('21', 350)
    with subprocess.Popen(['wf-recorder', '-D', '-o', output, '-c', 'libx264', '-x', 'yuv420p',
                           '-p', 'preset=ultrafast', '-p', 'crf=12', '-f', str(path)]) as recorder:
        try:
            switch_tabs('21' * 4, 1150)
        finally:
            recorder.send_signal(signal.SIGINT)
            recorder.wait(timeout=15)
    if recorder.returncode:
        raise SystemExit(f'wf-recorder exited with {recorder.returncode}')


def page(red, green, blue):
    if red > 225 and max(green, blue) < 35:
        return 'red'
    if blue > 225 and max(green, red) < 35:
        return 'blue'
    return 'flash'


def check(path):
    pixels = subprocess.check_output([
        'ffmpeg', '-nostdin', '-v', 'error', '-xerror', '-i', str(path), '-vf',
        'crop=16:16:(iw-16)/2:(ih-16)/2,scale=1:1:flags=area,format=rgb24',
        '-fps_mode', 'passthrough', '-enc_time_base', '1:1000000', '-f', 'rawvideo', '-',
    ])
    frames = [page(*pixels[i:i + 3]) for i in range(0, len(pixels), 3)]
    sequence = [color for color, _ in groupby(frames)]
    if sequence != ['red'] + ['blue', 'red'] * 4:
        raise SystemExit(f'{frames.count("flash")} unexpected frames in {len(frames)} frames: {sequence}')
    print(f'{len(frames)} frames, 8 switches, 0 flashes')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description='Check eight switches between loaded red and blue tabs.')
    parser.add_argument('video', type=Path)
    parser.add_argument('--record', metavar='OUTPUT', help='Drive the focused browser on a test Sway output')
    args = parser.parse_args()
    if args.record:
        record(args.video, args.record)
    check(args.video)

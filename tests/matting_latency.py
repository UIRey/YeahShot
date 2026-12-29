"""Measure first-use versus preloaded 768 worker. Pass the portable exe and a local image."""
import subprocess, sys, time, statistics, hashlib
from PIL import Image
import psutil

frame = b'MTG1' + Image.open(sys.argv[2]).convert('RGB').resize((768,768), Image.Resampling.BILINEAR).tobytes()
hashes = set()
for warmup in (False, True):
    args = [sys.argv[1], '--yeahshot-matting-worker-v1']
    if warmup:
        args.append('--warmup')
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          creationflags=subprocess.CREATE_NO_WINDOW) as p:
        try:
            if warmup:
                time.sleep(7)
            proc = psutil.Process(p.pid)
            times = []
            for _ in range(6):
                start = time.perf_counter()
                p.stdin.write(frame)
                p.stdin.flush()
                mask = p.stdout.read(768**2)
                times.append(time.perf_counter()-start)
                assert len(mask)==768**2 and min(mask)<128<=max(mask)
                hashes.add(hashlib.sha256(mask).hexdigest())
            print("preloaded" if warmup else "cold", times[0],statistics.median(times[1:]),
                  proc.memory_info().rss/2**20, flush=True)
        finally:
            p.stdin.close()
            p.wait(timeout=10)
assert len(hashes)==1, "Warmup changed output"

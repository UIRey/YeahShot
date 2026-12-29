"""Exercise the real packaged worker in an isolated portable folder."""
import os, sys, subprocess, time, tempfile, shutil, zipfile, io, random
from pathlib import Path
import psutil
import numpy as np
from PIL import Image

exe, weights, archive, *flags = sys.argv[1:]
preview = '--inspyrenet' in flags
side = 768 if preview else 1024
filename = 'inspyrenet-768.onnx' if preview else 'birefnet-lite-1024.onnx'
worker_args = ['--yeahshot-matting-worker-v1']
if '--cpu' in flags:
    worker_args.append('--cpu')
z=zipfile.ZipFile(archive)
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp)
    (root/'portable.flag').touch()
    models=root/('resources' if preview else 'data')/'models'
    models.mkdir(parents=True)
    shutil.copyfile(weights,models/filename)
    binary=root/'yeahshot.exe'
    shutil.copyfile(exe,binary)
    if preview:
        shutil.copyfile(Path(exe).with_name('DirectML.dll'), root/'DirectML.dll')
    with subprocess.Popen([str(binary),*worker_args],stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE,creationflags=subprocess.CREATE_NO_WINDOW) as child:
        proc=psutil.Process(child.pid)
        try:
            for name in random.Random(213).sample(sorted(p for p in z.namelist() if p.endswith('.jpg')),int(os.getenv('YS_BENCH_COUNT','5'))):
                img=Image.open(io.BytesIO(z.read(name))).convert('RGB').resize((side,side),Image.Resampling.BILINEAR)
                mask=Image.open(io.BytesIO(z.read(name.replace('-Image/','-Mask/')[:-4]+'.png'))).convert('L')
                start=time.perf_counter()
                child.stdin.write(b'MTG1'+img.tobytes())
                child.stdin.flush()
                data=child.stdout.read(side**2)
                assert len(data)==side**2,len(data)
                if preview:
                    assert min(data)<128<=max(data), 'Missing foreground or transparent background'
                dt=time.perf_counter()-start
                sel=np.asarray(Image.frombytes('L',(side,side),data).resize(mask.size))>127
                gt=np.asarray(mask)>127
                print(name,round(dt,3),round(proc.memory_info().peak_wset/2**20,1),round((sel&gt).sum()/max(1,(sel|gt).sum()),3),flush=True)
        finally:
            child.stdin.close()
            child.wait(timeout=10)
    # A truncated or modified file must never produce a mask.
    with (models/filename).open('r+b') as f:
        first=f.read(1)
        f.seek(0)
        f.write(bytes([first[0]^1]))
    bad=subprocess.run([str(binary),*worker_args],input=b'MTG1'+bytes(3*side**2),
                       stdout=subprocess.PIPE,timeout=30,creationflags=subprocess.CREATE_NO_WINDOW)
    assert bad.stdout==b'' and bad.returncode==0
    print("Rejected same-size corrupt model")

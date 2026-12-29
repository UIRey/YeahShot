"""Benchmark local InSPyReNet alpha ONNX exports on the fixed DUTS-TE subset."""
import argparse
import csv
import io
import random
import time
import zipfile

import numpy as np
import onnxruntime as ort
import psutil
from PIL import Image


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive")
    parser.add_argument("model")
    parser.add_argument("report")
    parser.add_argument("--dml", action="store_true")
    args = parser.parse_args()
    opts = ort.SessionOptions()
    opts.intra_op_num_threads = 6
    opts.enable_cpu_mem_arena = False
    opts.enable_mem_pattern = False
    opts.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
    provider = "DmlExecutionProvider" if args.dml else "CPUExecutionProvider"
    if provider not in ort.get_available_providers():
        parser.error(f"{provider} unavailable")
    start = time.perf_counter()
    session = ort.InferenceSession(args.model, opts, providers=[provider])
    session.disable_fallback()
    if session.get_providers()[0] != provider:
        raise RuntimeError("Unexpected provider fallback")
    print(provider, "load seconds", time.perf_counter() - start)
    model_input = session.get_inputs()[0]
    batch, channels, height, width = model_input.shape
    if (batch, channels) != (1, 3) or height != width or width not in (640, 768, 1024):
        parser.error(f"Unexpected input {model_input.shape}")
    process = psutil.Process()
    with zipfile.ZipFile(args.archive) as data, open(args.report, "x", newline="") as file:
        writer = csv.writer(file)
        writer.writerow(["file", "seconds", "peak_mib", "iou"])
        names = sorted(p for p in data.namelist() if p.endswith(".jpg"))
        sample = random.Random(213).sample(names, 100)
        for idx, path in enumerate(sample[:2] + sample):
            src = Image.open(io.BytesIO(data.read(path))).convert("RGB")
            x = np.array(src.resize((width, height), Image.Resampling.BILINEAR), dtype=np.float32)
            x /= 255
            x -= [0.485, 0.456, 0.406]
            x /= [0.229, 0.224, 0.225]
            inputs = {model_input.name: x.transpose(2, 0, 1).copy()[None]}
            start = time.perf_counter()
            out = session.run(None, inputs)[0]
            elapsed = time.perf_counter() - start
            if out.shape != (1, 1, height, width) or not np.isfinite(out).all():
                raise ValueError(f"Invalid alpha output for {path}")
            if out.min() < -1e-5 or out.max() > 1.00001:
                raise ValueError("Expected normalized alpha, got values outside [0,1]")
            if idx < 2:
                print("warmup seconds", elapsed)
                continue
            mask_path = path.replace("-Image/", "-Mask/")[:-4] + ".png"
            target = np.asarray(Image.open(io.BytesIO(data.read(mask_path))).convert("L")) > 127
            alpha = np.rint(out[0, 0].clip(0, 1) * 255).astype("uint8")
            pred = np.asarray(Image.fromarray(alpha).resize(src.size)) > 127
            iou = (pred & target).sum() / max(1, (pred | target).sum())
            peak = getattr(process.memory_info(), "peak_wset", 0)
            writer.writerow([path, round(elapsed, 3), round(peak / 2**20, 1), round(iou, 5)])
            file.flush()


if __name__ == "__main__":
    main()

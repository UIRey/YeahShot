// Keep the last sample of each stage in the WebView Performance timeline.
// Command round trips include native work and scheduling, not only transport.
export function captureTiming(stage: string, start: number) {
  const name = "YeahShot/" + stage;
  try {
    performance.clearMeasures(name);
    performance.measure(name, { start });
  } catch {
    // Diagnostics must never block an export on an older runtime.
  }
}

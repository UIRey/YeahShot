/** Copy a physical rectangle to (0, 0) without allocating a cropped RGBA array.
 * Callers supply integer bounds clipped to the decoded, tightly packed frame.
 */
export function putFrameRegion(
  ctx: CanvasRenderingContext2D,
  rgba: Uint8ClampedArray<ArrayBuffer>,
  frameWidth: number,
  x: number,
  y: number,
  width: number,
  height: number
) {
  const stride = frameWidth * 4;
  const rows = rgba.subarray(y * stride, (y + height) * stride);
  const source = new ImageData(rows, frameWidth, height);
  ctx.putImageData(source, -x, 0, x, 0, width, height);
}

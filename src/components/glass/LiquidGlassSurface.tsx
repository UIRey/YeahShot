import React, { useEffect, useRef } from "react";
import type { GlassTier } from "@/lib/types";

interface LiquidGlassSurfaceProps {
  tier: GlassTier;
  cropTexture?:boolean;
  /** Optional frozen screen RGBA buffer for L2 WebGL2 optical refraction */
  bgRgba?: Uint8ClampedArray | null;
  bgWidth?: number;
  bgHeight?: number;
  /** Viewport bounding box in CSS pixels for sampling the exact region behind this glass element */
  rect?: { x: number; y: number; width: number; height: number };
  viewportWidth?: number;
  viewportHeight?: number;
  className?: string;
  innerClassName?: string;
  style?: React.CSSProperties;
  children: React.ReactNode;
}

const VERT_SRC = `#version 300 es
in vec2 a_pos;
out vec2 v_uv;
void main() {
  v_uv = a_pos * 0.5 + 0.5;
  gl_Position = vec4(a_pos, 0.0, 1.0);
}`;

const FRAG_SRC = `#version 300 es
precision highp float;
in vec2 v_uv;
uniform sampler2D u_tex;
uniform vec4 u_crop;
vec2 localUv(vec2 uv){return (uv-u_crop.xy)/u_crop.zw;}
uniform vec4 u_region;   // uv minX, minY, spanX, spanY
uniform vec2 u_size;     // panel CSS width, height
uniform vec2 u_viewport; // viewport CSS width, height
out vec4 outColor;

float sdRoundedBox(vec2 p, vec2 b, float r) {
  vec2 q = abs(p) - b + r;
  return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}

void main() {
  // Normalized aspect space with exact 16px CSS corner radius matching rounded-2xl
  vec2 aspect = vec2(u_size.x / max(u_size.y, 1.0), 1.0);
  vec2 p = (v_uv - 0.5) * 2.0 * aspect;
  float cornerR = min(32.0 / max(u_size.y, 1.0), 0.95);
  float dist = sdRoundedBox(p, aspect, cornerR);

  // Subtle rim-only optical refraction (zero distortion in interior so text never ghosts)
  float edgeMask = smoothstep(-0.18, 0.0, dist);
  vec2 pxToUv = 1.0 / max(u_viewport, vec2(1.0));
  vec2 refractDir = normalize(p + vec2(0.0001));
  vec2 refractUv = refractDir * edgeMask * 4.0 * pxToUv;

  // Map panel UV -> screen UV (flip Y for top-left image coordinates)
  vec2 baseScreenUv = vec2(
    u_region.x + v_uv.x * u_region.z,
    u_region.y + (1.0 - v_uv.y) * u_region.w
  );

  // 25-tap Vogel golden-angle disk Gaussian blur in FIXED screen pixels (9.5px radius)
  // Completely eliminates discrete 3x3 grid ghosting/double-text artifacts!
  const int SAMPLES = 25;
  const float GOLDEN_ANGLE = 2.39996323;
  float blurRadiusPx = 9.5;
  vec3 col = vec3(0.0);
  float wSum = 0.0;

  for (int i = 0; i < SAMPLES; i++) {
    float fi = float(i) + 0.5;
    float rNorm = sqrt(fi / float(SAMPLES));
    float theta = fi * GOLDEN_ANGLE;
    vec2 diskOff = vec2(cos(theta), sin(theta)) * (rNorm * blurRadiusPx) * pxToUv;

    // Gaussian radial weight for smooth creamy frosted glass
    float w = exp(-2.2 * rNorm * rNorm);
    vec2 sampleUv = clamp(baseScreenUv + diskOff + refractUv, 0.001, 0.999);
    col += texture(u_tex,localUv(sampleUv)).rgb * w;
    wSum += w;
  }
  col /= wSum;

  // Extremely subtle chromatic dispersion ONLY on the outermost 6% glass bezel
  float dispMask = smoothstep(-0.08, 0.0, dist);
  if (dispMask > 0.01) {
    vec2 disp = refractDir * dispMask * 1.4 * pxToUv;
    float rRim = texture(u_tex, localUv(clamp(baseScreenUv + disp, 0.001, 0.999))).r;
    float bRim = texture(u_tex, localUv(clamp(baseScreenUv - disp, 0.001, 0.999))).b;
    col = mix(col, vec3(rRim, col.g, bRim), dispMask * 0.25);
  }

  // Deepen frost tint for crisp foreground droplet & text readability + specular edge sheen
  col = mix(col, vec3(0.105, 0.108, 0.112), 0.64);
  float rim = smoothstep(-0.09, 0.0, dist) * 0.20;
  float topSheen = smoothstep(0.65, 1.0, v_uv.y) * 0.09;
  col += vec3(0.94, 0.945, 0.95) * (rim + topSheen);

  outColor = vec4(col, 0.97);
}`;

function compileShader(gl: WebGL2RenderingContext, type: number, src: string): WebGLShader | null {
  const shader = gl.createShader(type);
  if (!shader) return null;
  gl.shaderSource(shader, src);
  gl.compileShader(shader);
  if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
    gl.deleteShader(shader);
    return null;
  }
  return shader;
}

export const LiquidGlassSurface: React.FC<LiquidGlassSurfaceProps> = ({
  tier,
  cropTexture=false,
  bgRgba,
  bgWidth = 0,
  bgHeight = 0,
  rect,
  viewportWidth = 1,
  viewportHeight = 1,
  className = "",
  innerClassName = "",
  style,
  children,
}) => {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const glStateRef = useRef<{
    gl: WebGL2RenderingContext;
    program: WebGLProgram;
    quad: WebGLBuffer;
    vao: WebGLVertexArrayObject;
    tex: WebGLTexture;
    cropKey?:string;
    uploadedBuf: Uint8ClampedArray | null;
  } | null>(null);

  const [contextVersion, refreshContext] = React.useReducer((n: number) => n + 1, 0);
  const [fallback, setFallback] = React.useState(false);
  const useWebGL = tier === "L2" && Boolean(bgRgba) && bgWidth > 0 && bgHeight > 0 && Boolean(rect);

  // Keep allocations across moves. Dispose only on canvas removal or tier
  // change. Explicit context loss would break React StrictMode remounts.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!useWebGL || !canvas) return;
    const lost = (event: Event) => {
      event.preventDefault();
      glStateRef.current = null;
      setFallback(true);
    };
    const restored = () => refreshContext();
    canvas.addEventListener("webglcontextlost", lost);
    canvas.addEventListener("webglcontextrestored", restored);
    return () => {
      canvas.removeEventListener("webglcontextlost", lost);
      canvas.removeEventListener("webglcontextrestored", restored);
      const state = glStateRef.current;
      glStateRef.current = null;
      if (!state) return;
      const { gl, program, tex, quad } = state;
      gl.useProgram(null);
      gl.deleteTexture(tex);
      gl.deleteVertexArray(state.vao);
      gl.deleteBuffer(quad);
      gl.deleteProgram(program);
      queueMicrotask(()=>{if(!canvas.isConnected) gl.getExtension("WEBGL_lose_context")?.loseContext()});
    };
  }, [useWebGL]);

  useEffect(() => {
    if (!useWebGL || !canvasRef.current || !bgRgba || !rect) return;
    const canvas = canvasRef.current;

    const vw=Math.max(1,viewportWidth),vh=Math.max(1,viewportHeight);
    // 9.5 CSS px blur + 4 px refraction + linear filtering. Keep the full
    // source for movable independent windows, crop only fixed overlay bars.
    const sx=bgWidth/vw,sy=bgHeight/vh;
    const x=cropTexture?Math.min(bgWidth-1,Math.max(0,Math.floor((rect.x-16)*sx))):0;
    const y=cropTexture?Math.min(bgHeight-1,Math.max(0,Math.floor((rect.y-16)*sy))):0;
    const tw=cropTexture?Math.max(1,Math.min(bgWidth,Math.ceil((rect.x+rect.width+16)*sx))-x):bgWidth;
    const th=cropTexture?Math.max(1,Math.min(bgHeight,Math.ceil((rect.y+rect.height+16)*sy))-y):bgHeight;
    const key=[x,y,tw,th,bgWidth,bgHeight].join("/");
    let state = glStateRef.current;
    if (!state) {
      const gl = canvas.getContext("webgl2", { alpha: true, antialias: false, premultipliedAlpha: true });
      if (!gl || gl.isContextLost() || Math.max(tw, th) > gl.getParameter(gl.MAX_TEXTURE_SIZE)) {
        setFallback(true);
        return;
      }

      const vs = compileShader(gl, gl.VERTEX_SHADER, VERT_SRC);
      const fs = compileShader(gl, gl.FRAGMENT_SHADER, FRAG_SRC);
      const program = vs && fs ? gl.createProgram() : null;
      if (program && vs && fs) {
        gl.attachShader(program, vs);
        gl.attachShader(program, fs);
        gl.linkProgram(program);
        gl.detachShader(program, vs);
        gl.detachShader(program, fs);
      }
      gl.deleteShader(vs);
      gl.deleteShader(fs);
      if (!program || !gl.getProgramParameter(program, gl.LINK_STATUS)) {
        gl.deleteProgram(program);
        setFallback(true);
        return;
      }

      const quad = gl.createBuffer();
      const tex = gl.createTexture();
      const vao=gl.createVertexArray();
      if (!quad || !tex || !vao) {
        gl.deleteVertexArray(vao);
        gl.deleteTexture(tex);
        gl.deleteBuffer(quad);
        gl.deleteProgram(program);
        setFallback(true);
        return;
      }
      gl.bindVertexArray(vao);
      gl.bindBuffer(gl.ARRAY_BUFFER, quad);
      gl.bufferData(
        gl.ARRAY_BUFFER,
        new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]),
        gl.STATIC_DRAW
      );
      const posLoc = gl.getAttribLocation(program, "a_pos");
      gl.enableVertexAttribArray(posLoc);
      gl.vertexAttribPointer(posLoc, 2, gl.FLOAT, false, 0, 0);

      gl.bindTexture(gl.TEXTURE_2D, tex);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);

      state = { gl, program, quad, vao, tex, uploadedBuf: null };
      glStateRef.current = state;
    }

    const { gl, program, tex } = state;
    const dpr = window.devicePixelRatio || 1;
    const cw = Math.max(1, Math.round(rect.width * dpr));
    const ch = Math.max(1, Math.round(rect.height * dpr));
    if (canvas.width !== cw || canvas.height !== ch) {
      canvas.width = cw;
      canvas.height = ch;
    }

    gl.bindTexture(gl.TEXTURE_2D, tex);
    if (state.uploadedBuf !== bgRgba||state.cropKey!==key) {
      gl.pixelStorei(gl.UNPACK_ROW_LENGTH,bgWidth);
      gl.pixelStorei(gl.UNPACK_SKIP_PIXELS,x);
      gl.pixelStorei(gl.UNPACK_SKIP_ROWS,y);
      gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA,tw,th,0,gl.RGBA,gl.UNSIGNED_BYTE,bgRgba);
      gl.pixelStorei(gl.UNPACK_ROW_LENGTH,0);
      gl.pixelStorei(gl.UNPACK_SKIP_PIXELS,0);
      gl.pixelStorei(gl.UNPACK_SKIP_ROWS,0);
      state.cropKey=key;
      state.uploadedBuf = bgRgba;
    }

    gl.viewport(0, 0, cw, ch);
    gl.useProgram(program);

    const uRegion = gl.getUniformLocation(program, "u_region");
    const uSize = gl.getUniformLocation(program, "u_size");
    const uViewport = gl.getUniformLocation(program, "u_viewport");
    gl.uniform4f(gl.getUniformLocation(program,"u_crop"),x/bgWidth,y/bgHeight,tw/bgWidth,th/bgHeight);

    gl.uniform4f(
      uRegion,
      rect.x / vw,
      rect.y / vh,
      rect.width / vw,
      rect.height / vh
    );
    gl.uniform2f(uSize, rect.width, rect.height);
    gl.uniform2f(uViewport, vw, vh);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    setFallback(false);
  }, [contextVersion, useWebGL, cropTexture, bgRgba, bgWidth, bgHeight, rect?.x, rect?.y, rect?.width, rect?.height, viewportWidth, viewportHeight]);

  // If L2 has no static bg texture (e.g., Settings window), gracefully style with L1 frosted glass
  const effectiveTier: GlassTier = tier === "L2" && (!useWebGL || fallback) ? "L1" : tier;

  return (
    <div className={`glass-surface ${className}`} data-tier={effectiveTier} style={style}>
      {useWebGL && (
        <canvas
          hidden={fallback}
          ref={canvasRef}
          className="pointer-events-none absolute inset-0 h-full w-full rounded-[inherit]"
          aria-hidden="true"
        />
      )}
      <div className={`relative z-10 flex h-full w-full flex-col min-h-0 ${innerClassName}`}>
        {children}
      </div>
    </div>
  );
};

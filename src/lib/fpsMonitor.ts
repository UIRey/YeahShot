import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import type { GlassTier } from "@/lib/types";

const TIER_ORDER: GlassTier[] = ["L2", "L1", "L0"];

function stepDownTier(tier: GlassTier): GlassTier {
  const idx = TIER_ORDER.indexOf(tier);
  if (idx < 0 || idx >= TIER_ORDER.length - 1) return "L0";
  return TIER_ORDER[idx + 1];
}

function stepUpTier(tier: GlassTier, cap: GlassTier): GlassTier {
  const idx = TIER_ORDER.indexOf(tier);
  const capIdx = TIER_ORDER.indexOf(cap);
  if (idx <= capIdx) return cap;
  return TIER_ORDER[idx - 1];
}

let cachedWebGL2Support: boolean | null = null;
export function hasWebGL2HardwareSupport(): boolean {
  if (cachedWebGL2Support !== null) return cachedWebGL2Support;
  try {
    const canvas = document.createElement("canvas");
    const gl = canvas.getContext("webgl2");
    if (!gl) {
      cachedWebGL2Support = false;
      return false;
    }
    try {
    const debugExt = gl.getExtension("WEBGL_debug_renderer_info");
    if (debugExt) {
      const renderer = String(gl.getParameter(debugExt.UNMASKED_RENDERER_WEBGL) || "").toLowerCase();
      // Software renderers (SwiftShader / Microsoft Basic Render Driver / Remote Desktop) should immediately step down
      if (
        renderer.includes("swiftshader") ||
        renderer.includes("basic render") ||
        renderer.includes("llvmpipe")
      ) {
        cachedWebGL2Support = false;
        return false;
      }
    }
    cachedWebGL2Support = true;
    return true;
    }finally{gl.getExtension("WEBGL_lose_context")?.loseContext()}
  } catch {
    cachedWebGL2Support = false;
    return false;
  }
}

/**
 * V2.0 Adaptive Glass Tier Monitor:
 * Tracks live rAF frame pacing only while overlay is active, stepping down L2 -> L1 -> L0
 * smoothly when integrated GPU / RDP drops below 40fps, and reporting live metrics to backend.
 */
export function useAdaptiveGlassTier(
  configuredTier: GlassTier,
  adaptiveEnabled: boolean,
  active: boolean
): { effectiveTier: GlassTier; liveFps: number } {
  const [effectiveTier, setEffectiveTier] = useState<GlassTier>(configuredTier);
  const [liveFps, setLiveFps] = useState<number>(60);
  const tierRef = useRef<GlassTier>(configuredTier);

  useEffect(() => {
    let initial = configuredTier;
    if (active && adaptiveEnabled && initial === "L2" && !hasWebGL2HardwareSupport()) {
      initial = "L1";
    }
    tierRef.current = initial;
    setEffectiveTier(initial);
    if (active) {
      void invoke("report_runtime_glass", { tier: initial, fps: 60 }).catch(() => {});
    }
  }, [configuredTier, adaptiveEnabled, active]);

  useEffect(() => {
    if (!active || !adaptiveEnabled) return;

    let rafId = 0;
    let windowStart = performance.now();
    let frameCount = 0;
    let consecutiveLowWindows = 0;
    let consecutiveHighWindows = 0;
    let lastReportAt = 0;

    let sampleUntil=performance.now()+1550;
    const tick = (now: number) => {
      if(now>sampleUntil){rafId=0;return}
      frameCount += 1;
      const elapsed = now - windowStart;

      if (elapsed >= 700) {
        const fps = Math.min(240, Math.round((frameCount * 1000) / elapsed));
        setLiveFps(fps);

        if (fps < 40) {
          consecutiveLowWindows += 1;
          consecutiveHighWindows = 0;
          if (consecutiveLowWindows >= 2 && tierRef.current !== "L0") {
            const next = stepDownTier(tierRef.current);
            tierRef.current = next;
            setEffectiveTier(next);
            consecutiveLowWindows = 0;
            void invoke("report_runtime_glass", { tier: next, fps }).catch(() => {});
            lastReportAt = now;
          }
        } else if (fps >= 55) {
          consecutiveLowWindows = 0;
          consecutiveHighWindows += 1;
          if (
            consecutiveHighWindows >= 6 &&
            tierRef.current !== configuredTier &&
            (configuredTier !== "L2" || hasWebGL2HardwareSupport())
          ) {
            const next = stepUpTier(tierRef.current, configuredTier);
            tierRef.current = next;
            setEffectiveTier(next);
            consecutiveHighWindows = 0;
            void invoke("report_runtime_glass", { tier: next, fps }).catch(() => {});
            lastReportAt = now;
          }
        } else {
          consecutiveLowWindows = 0;
          consecutiveHighWindows = 0;
        }

        if (now - lastReportAt >= 2000) {
          lastReportAt = now;
          void invoke("report_runtime_glass", { tier: tierRef.current, fps }).catch(() => {});
        }

        windowStart = now;
        frameCount = 0;
      }

      rafId = window.requestAnimationFrame(tick);
    };

    const wake=()=>{
      const now=performance.now();
      sampleUntil=now+1550;
      if(!rafId){
        windowStart=now;
        frameCount=0;
        rafId=window.requestAnimationFrame(tick)
      }
    };
    const signals=["pointermove","pointerdown","keydown","wheel"];
    signals.forEach(name=>window.addEventListener(name,wake,{passive:true}));
    wake();
    return () => {
      signals.forEach(name=>window.removeEventListener(name,wake));
      if (rafId) window.cancelAnimationFrame(rafId);
    };
  }, [active, adaptiveEnabled, configuredTier]);

  return { effectiveTier, liveFps };
}

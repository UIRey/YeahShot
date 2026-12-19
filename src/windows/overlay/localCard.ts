import type { DetectedWindow } from "@/lib/types";

// Search the full-resolution frame around the pointer, independently of the
// downsampled desktop detector. Never read back or modify the display canvas.
export function localCard(
  pixels: Uint8ClampedArray, width: number, height: number, px: number, py: number,
  scale: number, zOrder: number,
): DetectedWindow | null {
  const x = Math.floor(px), y = Math.floor(py);
  if (x < 0 || x >= width || y < 0 || y >= height || pixels.length !== width * height * 4) return null;
  const reach = Math.round(150 * Math.max(1, Math.min(2, scale)));
  const min = 24;
  // Adjacent-pixel contrast avoids treating gradual background changes as edges.
  const edge = (i: number, step: number) => Math.max(
    Math.abs(pixels[i] - pixels[i-step]),
    Math.abs(pixels[i+1] - pixels[i+1-step]),
    Math.abs(pixels[i+2] - pixels[i+2-step])
  );
  // Vote across parallel scan lines so an interior logo, rounded corners or
  // the pointer being close to a corner cannot hide a straight boundary.
  function sides(vertical: boolean, positive: boolean) {
    const center = vertical ? x : y, cross = vertical ? y : x;
    const limit = vertical ? width : height, other = vertical ? height : width;
    const stride = vertical ? 4 : width*4, along = vertical ? width*4 : 4;
    const rows: {pos:number; score:number}[] = [];
    for (let d = positive ? 1 : 0; d <= reach; d++) {
      const pos = center + (positive ? d : -d);
      if (pos <= 0 || pos >= limit) break;
      let hits = 0, strength = 0;
      for (let off = -36; off <= 36; off += 3) {
        const q = cross + off;
        if (q < 0 || q >= other) continue;
        const delta = edge(pos*stride + q*along, stride);
        if (delta >= 6) { hits++; strength += Math.min(24, delta); }
      }
      if (hits >= 5) rows.push({pos, score:(hits*12+strength)/(1+d/75)});
    }
    return rows.sort((a,b)=>b.score-a.score).slice(0,10);
  }
  const left = sides(true,false), right = sides(true,true);
  if (!left.length || !right.length) return null;
  const top = sides(false,false), bottom = sides(false,true);
  if (!top.length || !bottom.length) return null;
  function supported(pos:number, start:number, length:number, vertical:boolean) {
    const stride = vertical ? 4 : width*4, along = vertical ? width*4 : 4;
    const margin = Math.min(16, Math.floor(length * 0.21));
    let hits = 0, gap = 0, strength = 0;
    for (let i=0;i<17;i++) {
      const q = start + margin + Math.floor(i*(length-2*margin-1)/16);
      const contrast=edge(pos*stride+q*along,stride);
      strength+=Math.min(contrast,60);
      if (contrast>=6) {hits++;gap=0;}
      else if (++gap>2) return 0;
    }
    return hits>=14 ? strength/17 : 0;
  }
  let best: DetectedWindow | null = null, quality=0;
  for (const {pos:l} of left) for (const {pos:r} of right) {
    const w=r-l;
    if (w<min || w>reach) continue;
    for (const {pos:t} of top) for (const {pos:b} of bottom) {
      const h=b-t;
      if(h<min || h>reach || Math.max(w,h)>Math.min(w,h)*2.5) continue;
      const a=supported(l,t,h,true);
      if(!a) continue;
      const strength=Math.min(a,supported(r,t,h,true),supported(t,l,w,false),supported(b,l,w,false));
      if(!strength) continue;
      // Straight edges must end near the corners. This also rejects a
      // rectangle formed by the empty gutter between adjacent tiles.
      let turns=0, ends=0;
      const inset=Math.min(18,Math.floor(Math.min(w,h)*0.22));
      for (const [u,dx] of [[l,1],[r,-1]]) for (const [v,dy] of [[t,1],[b,-1]]) {
        const outsideX=u-dx*4, outsideY=v-dy*4;
        const cutoff=Math.max(6,strength*0.5);
        if (outsideX<0||outsideX>=width||outsideY<0||outsideY>=height ||
          (edge((outsideY*width+u)*4,4)<cutoff && edge((v*width+outsideX)*4,width*4)<cutoff &&
           (edge(((v+dy*inset)*width+u)*4,4)>=6 && edge((v*width+u+dx*inset)*4,width*4)>=6))) { turns++; ends |= dy>0 ? 1 : 2; }
      }
      if(turns<2 || ends!==3) continue;
      const score=strength*(1+turns*0.12)*(w===h?1.4:Math.abs(w-h)<=2?1.2:1)/Math.pow(w*h,0.15);
      if(score<=quality) continue;
      quality=score;
      best={x:l,y:t,width:w,height:h,kind:"card",source:"visual",title:"视觉卡片",zOrder};
    }
  }
  return best;
}

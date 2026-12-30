const tile = 64
type Patch = Map<number, Uint8Array>

// Only touched alpha tiles enter history. Swapping the saved bytes makes the
// same patch usable in both directions without keeping a second snapshot.
export class Pixels {
  readonly mask: Uint8Array
  readonly output: Uint8ClampedArray
  readonly undo: Patch[] = []
  readonly redo: Patch[] = []
  private patch: Patch = new Map()
  private dirty: [number,number,number,number] | null = null
  private mark(left:number,top:number,right:number,bottom:number){
    if(!this.dirty){ this.dirty=[left,top,right,bottom]; return }
    const d=this.dirty
    d[0]=Math.min(d[0],left)
    d[1]=Math.min(d[1],top)
    d[2]=Math.max(d[2],right)
    d[3]=Math.max(d[3],bottom)
  }
  takeDirty(): [number,number,number,number] | null {
    const d=this.dirty
    this.dirty=null
    return d ? [d[0],d[1],d[2]-d[0],d[3]-d[1]] : null
  }
  private base: Uint8ClampedArray
  constructor(readonly w:number, readonly h:number, readonly original:Uint8ClampedArray) {
    this.base=original
    this.output=original.slice()
    this.mask=new Uint8Array(w*h).fill(255)
  }
  reset(base:Uint8ClampedArray){
    if(base.length!==this.output.length)throw Error("图片加载失败")
    this.dirty=null
    this.base=base
    this.undo.length=this.redo.length=0
    this.patch.clear()
    for(let i=0;i<this.mask.length;i++)this.set(i,base[i*4+3])
  }
  private set(i:number,a:number){
    this.mask[i]=a
    const j=i*4
    const src=a===255?this.original:this.base
    for(let k=0;k<3;k++)this.output[j+k]=src[j+k]
    this.output[j+3]=Math.round(this.original[j+3]*a/255)
  }
  private swap(start:number,bytes:Uint8Array,readOnly=false){
    const width=Math.min(tile,this.w-start%this.w)
    if(!readOnly){
      const x=start%this.w, y=Math.floor(start/this.w)
      this.mark(x,y,x+width,Math.min(this.h,y+tile))
    }
    for(let y=0;y<tile&&start+y*this.w<this.mask.length;y++){
      const row=start+y*this.w
      for(let x=0;x<width;x++){
        const prev=this.mask[row+x]
        if(!readOnly)this.set(row+x,bytes[y*tile+x])
        bytes[y*tile+x]=prev
      }
    }
  }
  dab(cx:number,cy:number,r:number,restore:boolean){
    // Coordinates are in image space. A subpixel brush edits the pixel under the cursor.
    if(r<1){cx=Math.floor(cx)+0.5;cy=Math.floor(cy)+0.5;r=0.5}
    const x0=Math.max(0,Math.floor(cx-r)), x1=Math.min(this.w,Math.ceil(cx+r))
    const y0=Math.max(0,Math.floor(cy-r)), y1=Math.min(this.h,Math.ceil(cy+r))
    let changed=false
    for(let y=y0;y<y1;y++){
      for(let x=x0;x<x1;x++){
        const i=y*this.w+x
        if(!this.original[i*4+3] || this.mask[i]===(restore?255:0))continue
        const weight=Math.min(1,r+.5-Math.hypot(x+.5-cx,y+.5-cy))
        if(weight<=0)continue
        const a=Math.round(this.mask[i]*(1-weight)+(restore?255:0)*weight)
        if(a===this.mask[i])continue
        const start=(y-y%tile)*this.w+x-x%tile
        if(!this.patch.has(start)){
          const bytes=new Uint8Array(tile*tile)
          this.swap(start,bytes,true)
          this.patch.set(start,bytes)
        }
        this.set(i,a)
        changed=true
      }
    }
    if(changed)this.mark(x0,y0,x1,y1)
  }
  cancel(){
    this.patch.forEach((bytes,start)=>this.swap(start,bytes))
    this.patch.clear()
  }
  commit(){
    if(!this.patch.size)return
    this.undo.push(this.patch)
    this.patch=new Map()
    this.redo.length=0
    while(this.undo.length>25||this.undo.length>1&&this.undo.reduce((n,p)=>n+p.size,0)>16384)this.undo.shift()
  }
  step(forward:boolean){
    this.commit()
    const patch=(forward?this.redo:this.undo).pop()
    if(!patch)return
    patch.forEach((bytes,start)=>this.swap(start,bytes))
    ;(forward?this.undo:this.redo).push(patch)
  }
}

// Synthetic cards with rounded corners, gradient backgrounds and detached labels.
const assert = require("node:assert/strict");
const {localCard} = require("../src/windows/overlay/localCard.ts");
const width=512,height=230;
const pixels=new Uint8ClampedArray(width*height*4);
function paint(x,y,v) {
  pixels.set([v, v+8, v+10, 255], (y*width+x)*4);
}
for(let y=0;y<height;y++) for(let x=0;x<width;x++) paint(x,y,40+Math.floor(x/11));
for(const [x0,size,contrast] of [[40,32,90],[120,60,8],[220,60,110],[320,100,40]]) {
  const radius=Math.round(size/6);
  for(let y=0;y<size;y++) for(let x=0;x<size;x++) {
    const dx=Math.max(radius-x,x+1-size+radius,0),dy=Math.max(radius-y,y+1-size+radius,0);
    if(dx*dx+dy*dy<=radius*radius)paint(x+x0,y+50,40+Math.floor((x+x0)/11)+contrast);
  }
  for(let x=3;x<size-3;x+=4)for(let y=0;y<10;y++)paint(x0+x,55+size+y,220);
  for(const x of [x0+5,x0+size/2,x0+size-4])for(const y of [56,50+size/2,50+size-4]) {
    const r=localCard(pixels,width,height,x,y,1,3);
    assert.deepEqual(r&&[r.x,r.y,r.width,r.height],[x0,50,size,size]);
  }
  assert.equal(localCard(pixels,width,height,x0+12,57+size,1,3),null);
}
assert.equal(localCard(pixels,width,height,200,90,1,0),null);
console.log("Local snap: 36 icon points, captions and gutter passed");

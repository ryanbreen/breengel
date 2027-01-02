//! GPU contract fixtures, independent of the rendering implementation and its expected pixels.
use crate::*;
use breengel_system::gpu::{self, abi as ga};

pub(crate) fn counters() -> Result<gpu::Counters, String> {
    Ok(gpu::counters())
}

/// Case-owned device resources with handle cleanup in Drop.
struct Fixture { context: bgl::Context, target: u64, texture: u64 }
impl Fixture {
    fn new(w:u32,h:u32) -> Result<Self,String> {
        let context=bgl::Context::new().map_err(|e|format!("CONTEXT_CREATE {}",outcome(e)))?;
        let target=gpu::target_create(ga::format::B8G8R8A8,w,h).map_err(|e|format!("TARGET_CREATE {}",outcome(e)))?;
        let texture=match gpu::texture_create(ga::format::B8G8R8A8,w,h) {
            Ok(t)=>t,Err(e)=>{gpu::resource_destroy(target);return Err(format!("TEXTURE_CREATE {}",outcome(e)));}
        };
        Ok(Self{context,target,texture})
    }
    fn clear(&mut self,w:u32,h:u32,color:u32)->Result<(),String>{
        self.context.begin(self.target,w,h);self.context.clear(color);
        self.context.submit().and_then(|f|f.wait(2_000_000_000)).map_err(|e|format!("draw fence {}",outcome(e)))
    }
    fn pixels(&self,w:u32,h:u32,stride:u32)->Result<Vec<u8>,String>{
        let mut bytes=vec![0xA5;stride as usize*h as usize];let mut record=[0;ga::record::SIZE];
        let r=gpu::readback(self.target,[0,0,w,h],&mut bytes,stride,&mut record);
        if r==0 {Ok(bytes)}else{Err(format!("READBACK {}",outcome(r)))}
    }
}
impl Drop for Fixture {
    fn drop(&mut self){gpu::resource_destroy(self.texture);gpu::resource_destroy(self.target);}
}

/// A rectangle outside its resource is refused before a byte moves, and another target stays as it was.
pub(crate) fn guard_pages() -> CaseResult {
    let mut f = Fixture::new(8, 4).cite("3")?;
    let mut canary = Fixture::new(8, 4).cite("3")?;
    canary.clear(8, 4, 0xff634221).cite("3")?;
    let before = canary.pixels(8, 4, 32).cite("3")?;
    let outside = [[u32::MAX, 0, 8, 4], [0, u32::MAX, 8, 4], [0, 0, u32::MAX, u32::MAX], [1, 0, 8, 4], [0, 1, 8, 4]];
    // The whole rectangle with a buffer that is a byte too short, and rectangles outside.
    for (rect, bytes) in [([0, 0, 8, 4], 127)].into_iter().chain(outside.map(|rect| (rect, 128))) {
        let mut pixels = vec![0xA5; bytes];
        let (answer, _) = gpu::upload(f.context.handle(), f.texture, rect, &pixels, 32, ga::upload_source::B8G8R8A8, ga::purpose::FIXTURE);
        ensure(answer == -ga::errno::EINVAL, "3, 4", format!("an upload of {rect:?} from {bytes} bytes was not refused: {}", outcome(answer)))?;
        let answer = gpu::readback(f.target, rect, &mut pixels, 32, &mut [0; ga::record::SIZE]);
        ensure(answer == -ga::errno::EINVAL, "3, 4", format!("a readback of {rect:?} into {bytes} bytes was not refused: {}", outcome(answer)))?;
        ensure(pixels.iter().all(|&byte| byte == 0xA5), "3, 4", "a refused readback wrote into the buffer")?;
    }
    f.clear(8, 4, 0xff112233).cite("3")?;
    ensure(canary.pixels(8, 4, 32).cite("3")? == before, "3", "drawing changed another target")
}

// Padding belongs to the caller on both sides of a GPU transfer.
pub(crate) fn stride_padding()->CaseResult {
    let mut f=Fixture::new(14,18).cite("3")?;
    for (source,bpp) in [(ga::upload_source::B8G8R8A8,4usize),(ga::upload_source::R8G8B8,3)] {
        let stride=14*bpp+20;let mut bytes=vec![0xA5;stride*18];
        for y in 0..18 {for x in 0..14 {let p=y*stride+x*bpp;
            bytes[p..p+bpp].copy_from_slice(if bpp==4 {&[33,66,99,255]}else{&[99,66,33]});
        }}
        let unchanged=bytes.clone();
        let (r,_)=gpu::upload(f.context.handle(),f.texture,[0,0,14,18],&bytes,stride as u32,source,ga::purpose::FIXTURE);
        ensure(r==0,"3","padded UPLOAD failed")?;
        ensure(bytes==unchanged,"3","UPLOAD changed its source or padding")?;
        f.context.begin(f.target,14,18);f.context.copy(f.texture,&[[0,0,14,18,0,0]]);
        f.context.submit().and_then(|s|s.wait(2_000_000_000)).map_err(|r|format!("copy {}",outcome(r))).cite("3")?;
        let pixels=f.pixels(14,18,76).cite("3")?;
        for row in pixels.chunks_exact(76) {
            ensure(row[..56].chunks_exact(4).all(|p|p==[33,66,99,255]),"3","padded transfer changed a pixel")?;
            ensure(row[56..].iter().all(|&p|p==0xA5),"3","READBACK overwrote row padding")?;
        }
    }Ok(())
}

// Three-byte upload and readback conversion (§2).
pub(crate) fn bpp3_bpp4()->CaseResult {
    let mut f=Fixture::new(14,18).cite("2")?;
    let rgb:Vec<u8>=(0..14*18).flat_map(|n|[(n%251) as u8,73,29]).collect();
    let (r,_)=gpu::upload(f.context.handle(),f.texture,[0,0,14,18],&rgb,42,ga::upload_source::R8G8B8,ga::purpose::FIXTURE);
    ensure(r==0,"2","three-byte RGB upload failed")?;
    f.context.begin(f.target,14,18);f.context.copy(f.texture,&[[0,0,14,18,0,0]]);
    f.context.submit().and_then(|s|s.wait(2_000_000_000)).map_err(|e|format!("conversion fence {}",outcome(e))).cite("2")?;
    let bgra=f.pixels(14,18,56).cite("2")?;
    ensure(bgra.chunks_exact(4).zip(rgb.chunks_exact(3)).all(|(b,r)|b==[r[2],r[1],r[0],255]),"2","three-byte upload changed channel order or alpha")?;
    // Exercise the public pixel-format conversion on the device's actual readback, with
    // a three-byte destination and row sentinels, rather than drawing a three-byte target.
    let mut rgb_out=vec![0xA5;48*18];
    libgfx::surface::convert(&bgra,56,14,18,&mut rgb_out,48,libgfx::surface::Format::RGB).cite("2")?;
    for (n,row) in rgb_out.chunks_exact(48).enumerate(){
        ensure(row[..42]==rgb[n*42..(n+1)*42] && row[42..].iter().all(|&b|b==0xA5),"2","three-byte readback conversion changed a pixel or padding")?;
    }Ok(())
}

// gpu-raster: §5.9 uploads whole pixels and clips the GPU copy at the destination row.
pub(crate) fn copy_row_clip()->CaseResult {
    let mut f=Fixture::new(8,4).cite("5.9")?;
    let pixels=[17,34,51,255].repeat(8*4);
    let (r,_)=gpu::upload(f.context.handle(),f.texture,[0,0,8,4],&pixels,32,ga::upload_source::B8G8R8A8,ga::purpose::FIXTURE);
    ensure(r==0,"5.9","upload fixture failed")?;
    f.clear(8,4,0xff000000).cite("5.9")?;
    f.context.begin(f.target,8,4);f.context.copy(f.texture,&[[5,1,13,2,0,0],[8,2,16,3,0,0]]);
    f.context.submit().and_then(|s|s.wait(2_000_000_000)).map_err(|e|format!("row copy {}",outcome(e))).cite("5.9")?;
    let actual=f.pixels(8,4,32).cite("5.9")?;
    for y in 0..4 {for x in 0..8 {
        let want=if y==1 && x>=5 {[17,34,51,255]}else{[0,0,0,255]};
        ensure(actual[(y*8+x)*4..(y*8+x+1)*4]==want,"5.9",format!("clipped uploaded row wrapped or missed pixel {x},{y}"))?;
    }}Ok(())
}

struct Placement {
    rect: vec4<f32>, clip: vec4<f32>, fade: vec4<u32>,
    viewport: vec4<f32>, image: vec4<f32>,
    // x: how opaque. y: 1 when u_plane and v_plane are the same one, with both colours in it.
    opacity: vec4<f32>,
};
@group(0) @binding(0) var y_plane: texture_2d<f32>;
@group(0) @binding(1) var u_plane: texture_2d<f32>;
@group(0) @binding(2) var v_plane: texture_2d<f32>;
@group(0) @binding(3) var<uniform> u: Placement;
@group(0) @binding(4) var nearest: sampler;
struct Vertex { @builtin(position) position: vec4<f32>, @location(0) p: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) index:u32)->Vertex {
    let corner=vec2<f32>(f32(index&1u),f32(index>>1u));
    let p=u.rect.xy+corner*u.rect.zw;
    let local=p-u.viewport.zw;
    var out:Vertex;
    out.position=vec4<f32>(local.x/u.viewport.x*2.0-1.0,1.0-local.y/u.viewport.y*2.0,0.0,1.0);
    out.p=p;
    return out;
}
// libyuv YuvI601Constants / YuvPixel: fixed-point, including its rounding bias.
fn rgb_at(pixel:vec2<i32>)->vec3<f32> {
    let p=clamp(pixel,vec2<i32>(0),vec2<i32>(u.image.xy)-vec2<i32>(1));
    let y=i32(round(textureLoad(y_plane,p,0).r*255.0));
    let cb=i32(round(textureLoad(u_plane,p/2,0).r*255.0))-128;
    let last=textureLoad(v_plane,p/2,0);
    let cr=i32(round(select(last.r,last.g,u.opacity.y>0.5)*255.0))-128;
    let l=((y*257*18997)>>16)-1160;
    let rgb=vec3<f32>(clamp(vec3<i32>((l+102*cr)>>6,(l-25*cb-52*cr)>>6,(l+128*cb)>>6),vec3<i32>(0),vec3<i32>(255)))/255.0;
    return shown(rgb);
}
// The target takes these values as they are, or light it encodes itself.
fn shown(rgb:vec3<f32>)->vec3<f32> {
    if u.image.w<0.5 { return select(pow((rgb+0.055)/1.055,vec3<f32>(2.4)),rgb/12.92,rgb<=vec3<f32>(0.04045)); }
    return rgb;
}
// The colour at `t` between the four a gather returns, which run w z over x y.
fn between(four:vec4<f32>,t:vec2<f32>)->f32 {
    return mix(mix(four.w,four.z,t.x),mix(four.x,four.y,t.x),t.y);
}
// Enlarged: Catmull-Rom over 4x4 pixels of brightness, which keeps the edges of text and of a
// 1080p picture on a larger screen crisp where linear filtering blurs them. It is held within
// the four pixels around the place, so no edge gets a halo. The eye sees colour far less
// sharply, and it has half the size anyway: it stays linear, after nearest 2x2 as at 1:1.
// Gathers read four pixels at once, so this takes fewer reads than four pixels one by one.
fn enlarged(uv:vec2<f32>)->vec3<f32> {
    let pos=uv-0.5; let base=floor(pos); let t=pos-base;
    // Where four pixels meet: these four, then two on, two down and both.
    let a=textureGather(0,y_plane,nearest,base/u.image.xy);
    let b=textureGather(0,y_plane,nearest,(base+vec2<f32>(2.0,0.0))/u.image.xy);
    let c=textureGather(0,y_plane,nearest,(base+vec2<f32>(0.0,2.0))/u.image.xy);
    let d=textureGather(0,y_plane,nearest,(base+vec2<f32>(2.0,2.0))/u.image.xy);
    let t2=t*t; let t3=t2*t;
    let w0=-0.5*t+t2-0.5*t3; let w1=1.0-2.5*t2+1.5*t3; let w2=0.5*t+2.0*t2-1.5*t3; let w3=-0.5*t2+0.5*t3;
    let across=vec4<f32>(w0.x,w1.x,w2.x,w3.x); let down=vec4<f32>(w0.y,w1.y,w2.y,w3.y);
    let sharp=dot(down,vec4<f32>(dot(across,vec4<f32>(a.wz,b.wz)),dot(across,vec4<f32>(a.xy,b.xy)),
        dot(across,vec4<f32>(c.wz,d.wz)),dot(across,vec4<f32>(c.xy,d.xy))));
    let around=vec4<f32>(a.y,b.x,c.z,d.w);
    let low=min(min(around.x,around.y),min(around.z,around.w));
    let high=max(max(around.x,around.y),max(around.z,around.w));
    let y=clamp(sharp,low,high)*255.0;
    // Two neighbouring pixels share a colour unless the first is odd.
    let first=vec2<i32>(base);
    let part=t*vec2<f32>(first&vec2<i32>(1));
    let corner=(vec2<f32>(first>>vec2<u32>(1u))+1.0)/vec2<f32>(textureDimensions(u_plane));
    let cb=between(textureGather(0,u_plane,nearest,corner),part)*255.0-128.0;
    var cr:f32;
    if u.opacity.y>0.5 { cr=between(textureGather(1,v_plane,nearest,corner),part)*255.0-128.0; }
    else { cr=between(textureGather(0,v_plane,nearest,corner),part)*255.0-128.0; }
    // As in rgb_at, and the same value wherever the picture is even: its shift rounds down where
    // the target rounds to the nearest.
    let l=floor(y*(257.0*18997.0/65536.0))-1160.0;
    let rgb=vec3<f32>(l+102.0*cr,l-25.0*cb-52.0*cr,l+128.0*cb)/64.0-(0.5-1.0/128.0);
    return shown(clamp(rgb,vec3<f32>(0.0),vec3<f32>(255.0))/255.0);
}
@fragment fn fs(in:Vertex)->@location(0) vec4<f32> {
    let c=cos(u.image.z); let s=sin(u.image.z);
    // The old Pixels path fits first, then rotates the fitted picture about its centre.
    let fit=min(u.rect.z/u.image.x,u.rect.w/u.image.y);
    let q=in.p-u.rect.xy-u.rect.zw*0.5;
    let uv=vec2<f32>(c*q.x+s*q.y,-s*q.x+c*q.y)/fit+u.image.xy*0.5;
    if any(uv<vec2<f32>(0.0)) || any(uv>=u.image.xy) { discard; }
    // Each screen pixel covers `footprint` source pixels a side.
    let footprint=1.0/fit;
    var rgb:vec3<f32>;
    if footprint<0.999 {
        rgb=enlarged(uv);
    } else if footprint<=1.0 {
        // 1:1: linear filtering like the RGBA atlas, after nearest 2x2 chroma.
        let pos=uv-0.5; let base=vec2<i32>(floor(pos)); let t=fract(pos);
        rgb=mix(mix(rgb_at(base),rgb_at(base+vec2<i32>(1,0)),t.x),mix(rgb_at(base+vec2<i32>(0,1)),rgb_at(base+vec2<i32>(1,1)),t.x),t.y);
    } else if footprint<=8.0 {
        // Shrunk: the exact area average of the source pixels the screen pixel covers, each
        // weighted by its overlap, as libyuv's kFilterBox scaled it on the CPU. Uneven sampling
        // would turn fine text and one-pixel lines into moire.
        let lo=uv-vec2<f32>(footprint*0.5); let hi=uv+vec2<f32>(footprint*0.5);
        var sum=vec3<f32>(0.0); var total=0.0;
        for (var y=i32(floor(lo.y)); y<i32(ceil(hi.y)); y++) {
            let wy=min(hi.y,f32(y+1))-max(lo.y,f32(y));
            for (var x=i32(floor(lo.x)); x<i32(ceil(hi.x)); x++) {
                let w=wy*(min(hi.x,f32(x+1))-max(lo.x,f32(x)));
                sum+=rgb_at(vec2<i32>(x,y))*w; total+=w;
            }
        }
        rgb=sum/total;
    } else {
        // Shrunk more than 8x (small thumbnails of very large sources): 8x8 evenly spread taps.
        let step=footprint/8.0;
        let first=uv-vec2<f32>(footprint*0.5-step*0.5);
        var sum=vec3<f32>(0.0);
        for (var j=0;j<8;j++) {
            for (var i=0;i<8;i++) {
                sum+=rgb_at(vec2<i32>(floor(first+vec2<f32>(f32(i),f32(j))*step)));
            }
        }
        rgb=sum/64.0;
    }
    let a=clip_alpha(in.p,u.clip,u.fade)*u.opacity.x;
    return vec4<f32>(rgb*a,a);
}


var xe=Object.defineProperty;var H=(t,r)=>{for(var a in r)xe(t,a,{get:r[a],enumerable:!0,configurable:!0,set:(e)=>r[a]=()=>e})};var A=(t,r)=>()=>(t&&(r=t(t=0)),r);var Y,D,U,ye=async(t)=>{let r=t.createTexture({size:[1,1],format:"rgba8unorm",usage:U.renderAttachment|U.copySrc}),a=t.createBuffer({size:4,usage:D.mapRead|D.copyDst}),e=t.createCommandEncoder();e.beginRenderPass({colorAttachments:[{view:r.createView(),loadOp:"clear",clearValue:[1,0.5,0,1],storeOp:"store"}]}).end(),e.copyTextureToBuffer({texture:r},{buffer:a,bytesPerRow:256},[1,1]),t.queue.submit([e.finish()]);let n=await a.mapAsync(1).then(()=>Array.from(new Uint8Array(a.getMappedRange())),()=>[]);return r.destroy(),a.destroy(),n[0]===255&&n[1]===128&&n[2]===0&&n[3]===255},z=async()=>{let t=Reflect.get(navigator,"gpu");if(typeof GPU==="undefined"||!(t instanceof GPU))return;let r=await t.requestAdapter({powerPreference:"low-power"}).catch(()=>null);if(r===null||r.info.isFallbackAdapter||Y.test(r.info.description))return;return r.requestDevice().catch(()=>{return})},O,Z,K=async()=>{let t=await z();if(t===void 0)return!1;if(await ye(t))return O=t,!0;return t.destroy(),!1},J=async()=>{if(!await(Z??=K()))return;let t=O;return O=void 0,t??z()},$=()=>{let t=document.createElement("canvas").getContext("webgl2");if(t===null)return;let r=t.getExtension("WEBGL_debug_renderer_info"),a=String(t.getParameter(r===null?t.RENDERER:r.UNMASKED_RENDERER_WEBGL));return t.getExtension("WEBGL_lose_context")?.loseContext(),a},we=()=>new Promise((t)=>{if(typeof Worker==="undefined"||typeof OffscreenCanvas==="undefined"){t($());return}let r=URL.createObjectURL(new Blob([`
let renderer = null;
try {
  const gl = new OffscreenCanvas(1, 1).getContext("webgl2");
  if (gl !== null) {
    const debug = gl.getExtension("WEBGL_debug_renderer_info");
    renderer = String(gl.getParameter(debug === null ? gl.RENDERER : debug.UNMASKED_RENDERER_WEBGL));
    gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
} catch {}
postMessage(renderer);
`],{type:"text/javascript"})),a=new Worker(r),e=(n)=>{URL.revokeObjectURL(r),t(n)};a.addEventListener("message",(n)=>e(typeof n.data==="string"?n.data:$())),a.addEventListener("error",()=>e($()))}),Pe,W=()=>Pe??=we().then((t)=>t!==void 0&&!Y.test(t)),C=async()=>await(Z??=K())||await W(),Q=(t)=>{let r=Reflect.get(globalThis,"scheduler"),a=typeof r==="object"&&r!==null?Reflect.get(r,"postTask"):void 0;if(typeof a==="function")return Promise.resolve(Reflect.apply(a,r,[()=>{return},{delay:t}])).then(()=>{return});return new Promise((e)=>setTimeout(e,t))};var L=A(()=>{Y=/swiftshader|llvmpipe|softpipe|software/i,D={mapRead:1,copyDst:8,uniform:64},U={copySrc:1,copyDst:2,textureBinding:4,renderAttachment:16}});var G=(t,r,a)=>{let e=t/r,n=e>a.aspect?[1,a.aspect/e]:[e/a.aspect,1];n[0]/=a.zoom,n[1]/=a.zoom;let d=(v,h)=>Math.min(1-h/2,Math.max(h/2,v)),i=d(a.focusX-(a.targetX-0.5)*n[0],n[0]);return{span:n,center:[i,d(0.5,n[1])]}};var te=`#version 300 es
in vec2 aPosition;
out vec2 vUv;
void main() {
  vUv = aPosition * 0.5 + 0.5;
  gl_Position = vec4(aPosition, 0.0, 1.0);
}
`,re=(t)=>["#version 300 es","precision highp float;",...t.textures.map((r)=>`uniform sampler2D ${r.name};`),...Object.entries(t.uniforms).map(([r,a])=>`uniform ${a} ${r};`),"in vec2 vUv;","out vec4 outColor;","float atan2(float y, float x) { return atan(y, x); }",t.body].join(`
`);var ne=(t,r,a)=>{let e=t.createShader(r);if(e===null)throw new Error("WebGL cannot create a shader.");return t.shaderSource(e,a),t.compileShader(e),e},ae=(t,r,a)=>{let e=t.getContext("webgl2",{alpha:a.alpha,premultipliedAlpha:!0,antialias:!1,powerPreference:"high-performance"});if(e===null)throw new Error("WebGL 2 is not available.");e.getExtension("KHR_parallel_shader_compile");let n=e.createProgram();e.attachShader(n,ne(e,e.VERTEX_SHADER,te)),e.attachShader(n,ne(e,e.FRAGMENT_SHADER,re(r))),e.bindAttribLocation(n,0,"aPosition"),e.linkProgram(n),e.bindBuffer(e.ARRAY_BUFFER,e.createBuffer()),e.bufferData(e.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),e.STATIC_DRAW),e.enableVertexAttribArray(0),e.vertexAttribPointer(0,2,e.FLOAT,!1,0,0);let d=new Map(r.textures.map((c,m)=>{let y=e.createTexture();return e.activeTexture(e.TEXTURE0+m),e.bindTexture(e.TEXTURE_2D,y),e.texParameteri(e.TEXTURE_2D,e.TEXTURE_WRAP_S,e.CLAMP_TO_EDGE),e.texParameteri(e.TEXTURE_2D,e.TEXTURE_WRAP_T,e.CLAMP_TO_EDGE),e.texParameteri(e.TEXTURE_2D,e.TEXTURE_MAG_FILTER,e.LINEAR),e.texParameteri(e.TEXTURE_2D,e.TEXTURE_MIN_FILTER,c.mipmaps?e.LINEAR_MIPMAP_LINEAR:e.LINEAR),[c.name,{handle:y,unit:m,mipmaps:c.mipmaps}]})),i=(c)=>{let m=d.get(c);if(m===void 0)throw new Error(`Shader has no texture "${c}".`);return e.activeTexture(e.TEXTURE0+m.unit),e.bindTexture(e.TEXTURE_2D,m.handle),m},v,h=()=>{if(v!==void 0)return v;if(e.getProgramParameter(n,e.LINK_STATUS)!==!0)throw new Error(e.getProgramInfoLog(n)??"WebGL program failed to link.");e.useProgram(n);for(let[c,{name:m}]of r.textures.entries())e.uniform1i(e.getUniformLocation(n,m),c);return v=new Map(Object.keys(r.uniforms).map((c)=>[c,e.getUniformLocation(n,c)])),v};return{backend:"webgl2",setImage:(c,m)=>{let y=i(c);if(e.texImage2D(e.TEXTURE_2D,0,e.RGBA,e.RGBA,e.UNSIGNED_BYTE,m),y.mipmaps)e.generateMipmap(e.TEXTURE_2D)},draw:(c)=>{let m=h();e.viewport(0,0,t.width,t.height);for(let[y,b]of Object.entries(c)){let u=m.get(y);if(u===void 0||u===null)continue;if(typeof b==="number")e.uniform1f(u,b);else e.uniform2f(u,b[0],b[1])}e.drawArrays(e.TRIANGLES,0,3)},idle:async()=>{let c=e.fenceSync(e.SYNC_GPU_COMMANDS_COMPLETE,0);if(c===null)return;e.flush();while(!e.isContextLost()&&e.getSyncParameter(c,e.SYNC_STATUS)!==e.SIGNALED)await Q(4);e.deleteSync(c)},destroy:()=>{e.getExtension("WEBGL_lose_context")?.loseContext()}}};var oe=A(()=>{L()});var ie,B,M=(t)=>{let r=ie[t];if(r===void 0)throw new Error(`Unsupported shader type "${t}".`);return r},Ee=(t,r,a)=>{let e=a.split(",").map((i)=>i.trim().split(/\s+/)).filter((i)=>i.length===2),n=e.map(([i,v])=>`${v}_: ${M(i)}`).join(", "),d=e.map(([,i])=>`
  var ${i} = ${i}_;`).join("");return`fn ${r}(${n}) -> ${M(t)} {${d}`},Re=(t)=>{let r=t.body.lastIndexOf("void main() {"),a=t.body.lastIndexOf("}");if(r<0||a<r)throw new Error("Shader body must end with void main().");let e=`${t.body.slice(0,r)}fn shade(vUv: vec2f) -> vec4f {
  var outColor: vec4f;${t.body.slice(r+13,a)}  return outColor;
}
`,n=Object.keys(t.uniforms),d=new RegExp(`(?<![.\\w])(${n.join("|")})\\b`,"g"),i=e.replace(new RegExp(`^(${B}) (\\w+)\\(([^)]*)\\) \\{$`,"gm"),(v,h,c,m)=>Ee(h,c,m)).replace(new RegExp(`^const (${B}) (\\w+) =`,"gm"),(v,h,c)=>`const ${c}: ${M(h)} =`).replace(new RegExp(`\\b(${B}) (\\w+) =`,"g"),(v,h,c)=>`var ${c}: ${M(h)} =`).replace(new RegExp(`\\b(${B})\\(`,"g"),(v,h)=>`${M(h)}(`).replace(/\btextureLod\((\w+), /g,"textureSampleLevel($1, $1Sampler, ").replace(/\btexture\((\w+), /g,"textureSample($1, $1Sampler, ");return n.length===0?i:i.replace(d,"u.$1")},N=(t)=>Object.keys(t.uniforms),se=(t)=>{let r=N(t),a=r.length===0?"":`struct Uniforms {
${r.map((n)=>`  @align(16) ${n}: ${M(t.uniforms[n]??"")},`).join(`
`)}
}
@group(0) @binding(0) var<uniform> u: Uniforms;
`,e=t.textures.map((n,d)=>`@group(0) @binding(${1+d*2}) var ${n.name}: texture_2d<f32>;
@group(0) @binding(${2+d*2}) var ${n.name}Sampler: sampler;
`).join("");return`${a}${e}
struct Varyings {
  @builtin(position) position: vec4f,
  @location(0) uv: vec2f,
}

@vertex
fn vertexMain(@builtin(vertex_index) index: u32) -> Varyings {
  let corners = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  let corner = corners[index];
  return Varyings(vec4f(corner, 0.0, 1.0), corner * 0.5 + 0.5);
}

${Re(t)}
@fragment
fn fragmentMain(input: Varyings) -> @location(0) vec4f {
  return shade(input.uv);
}
`};var ce=A(()=>{ie={float:"f32",vec2:"vec2f",vec3:"vec3f",vec4:"vec4f",int:"i32"},B=Object.keys(ie).join("|")});var le={};H(le,{createWebgpuPass:()=>Ue});var j="rgba8unorm",Se=`
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var linear: sampler;
struct Varyings { @builtin(position) position: vec4f, @location(0) uv: vec2f }
@vertex
fn vertexMain(@builtin(vertex_index) index: u32) -> Varyings {
  let corners = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
  let corner = corners[index];
  return Varyings(vec4f(corner, 0.0, 1.0), vec2f(corner.x * 0.5 + 0.5, 0.5 - corner.y * 0.5));
}
@fragment
fn fragmentMain(input: Varyings) -> @location(0) vec4f {
  return textureSampleLevel(source, linear, input.uv, 0.0);
}
`,Te=(t,r)=>Math.floor(Math.log2(Math.max(t,r)))+1,Ae=async(t)=>{let r=t.createShaderModule({code:Se}),a=await t.createRenderPipelineAsync({layout:"auto",vertex:{module:r,entryPoint:"vertexMain"},fragment:{module:r,entryPoint:"fragmentMain",targets:[{format:j}]}}),e=t.createSampler({minFilter:"linear",magFilter:"linear"});return(n)=>{let d=t.createCommandEncoder();for(let i=1;i<n.mipLevelCount;i++){let v=t.createBindGroup({layout:a.getBindGroupLayout(0),entries:[{binding:0,resource:n.createView({baseMipLevel:i-1,mipLevelCount:1})},{binding:1,resource:e}]}),h=d.beginRenderPass({colorAttachments:[{view:n.createView({baseMipLevel:i,mipLevelCount:1}),loadOp:"clear",storeOp:"store"}]});h.setPipeline(a),h.setBindGroup(0,v),h.draw(3),h.end()}t.queue.submit([d.finish()])}},Ue=async(t,r,a,e)=>{let{queue:n}=e,d=navigator.gpu.getPreferredCanvasFormat(),i=e.createShaderModule({code:se(r)}),[v,h]=await Promise.all([e.createRenderPipelineAsync({layout:"auto",vertex:{module:i,entryPoint:"vertexMain"},fragment:{module:i,entryPoint:"fragmentMain",targets:[{format:d}]}}),r.textures.some((o)=>o.mipmaps)?Ae(e):()=>{}]),c=N(r),m=new Float32Array(Math.max(1,c.length)*4),y=e.createBuffer({size:m.byteLength,usage:D.uniform|D.copyDst}),b=e.createSampler({minFilter:"linear",magFilter:"linear",mipmapFilter:"linear"}),u=e.createTexture({size:[1,1],format:j,usage:U.textureBinding}),S=new Map(r.textures.map((o)=>[o.name,{mipmaps:o.mipmaps,texture:u}])),R,E=t.getContext("webgpu");if(!(E instanceof GPUCanvasContext))throw new Error("Canvas has no WebGPU context.");E.configure({device:e,format:d,alphaMode:a.alpha?"premultiplied":"opaque"});let w=(o,s,p)=>{let f=S.get(o);if(f===void 0)throw new Error(`Shader has no texture "${o}".`);if(f.texture!==u&&f.texture.width===s&&f.texture.height===p)return f.texture;if(f.texture!==u)f.texture.destroy();return f.texture=e.createTexture({size:[s,p],format:j,mipLevelCount:f.mipmaps?Te(s,p):1,usage:U.textureBinding|U.copyDst|U.renderAttachment}),R=void 0,f.texture},T=()=>R??=e.createBindGroup({layout:v.getBindGroupLayout(0),entries:[...c.length===0?[]:[{binding:0,resource:{buffer:y}}],...r.textures.flatMap((o,s)=>[{binding:1+s*2,resource:(S.get(o.name)?.texture??u).createView()},{binding:2+s*2,resource:b}])]});return{backend:"webgpu",setImage:(o,s)=>{let p=w(o,s.width,s.height);if(n.copyExternalImageToTexture({source:s},{texture:p},[s.width,s.height]),p.mipLevelCount>1)h(p)},draw:(o)=>{for(let[f,P]of c.entries()){let l=o[P];if(l===void 0)continue;if(typeof l==="number")m[f*4]=l;else m.set(l,f*4)}n.writeBuffer(y,0,m);let s=e.createCommandEncoder(),p=s.beginRenderPass({colorAttachments:[{view:E.getCurrentTexture().createView(),loadOp:"clear",clearValue:[0,0,0,0],storeOp:"store"}]});p.setPipeline(v),p.setBindGroup(0,T()),p.draw(3),p.end(),n.submit([s.finish()])},idle:()=>n.onSubmittedWorkDone(),destroy:()=>{E.unconfigure(),e.destroy()}}};var ue=A(()=>{L();ce()});var de=async(t,r,a)=>{let e=await J();if(e!==void 0){let{createWebgpuPass:n}=await Promise.resolve().then(() => (ue(),le)),d=await n(t,r,a,e).catch(()=>{return});if(d!==void 0)return d;e.destroy()}if(!await W())return;return ae(t,r,a)};var me=A(()=>{L();oe()});var fe;var pe=A(()=>{fe={uniforms:{uResolution:"vec2",uSpan:"vec2",uCenter:"vec2",uCamera:"vec2",uLight:"vec2",uTime:"float",uReveal:"float",uFocus:"float",uActive:"float",uImageSize:"vec2",uArtPad:"float",uPlateRect:"vec2"},textures:[{name:"uPlate",mipmaps:!0},{name:"uClean",mipmaps:!1},{name:"uData",mipmaps:!1}],body:`const float ASPECT = 2400.0 / 1028.0;
const vec2 EYE = vec2(0.5307, 0.5649);
const vec2 SINGULARITY = vec2(0.4808, 0.6424);
const vec2 LAMP = vec2(0.8620, 0.4950);

float hash(vec2 p) {
  p = fract(p * vec2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}

float noise(vec2 p) {
  vec2 i = floor(p);
  vec2 f = fract(p);
  vec2 u = f * f * (3.0 - 2.0 * f);
  return mix(
    mix(hash(i), hash(i + vec2(1.0, 0.0)), u.x),
    mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), u.x),
    u.y
  );
}

float box(vec2 uv, vec4 rect, float feather) {
  vec2 lo = smoothstep(rect.xy - feather, rect.xy + feather, uv);
  vec2 hi = 1.0 - smoothstep(rect.zw - feather, rect.zw + feather, uv);
  return lo.x * lo.y * hi.x * hi.y;
}

float disc(vec2 uv, vec2 center, float radius, float feather) {
  vec2 d = (uv - center) * vec2(ASPECT, 1.0);
  return 1.0 - smoothstep(radius - feather, radius + feather, length(d));
}

float luma(vec3 c) {
  return dot(c, vec3(0.2126, 0.7152, 0.0722));
}

float violetOf(vec3 c) {
  float magenta = min(c.r, c.b) - c.g;
  return smoothstep(0.04, 0.22, magenta) * smoothstep(0.28, 0.72, c.b);
}

float warmOf(vec3 c) {
  float warm = (c.r - c.b) * smoothstep(-0.02, 0.14, c.g - c.b);
  return smoothstep(0.05, 0.24, warm) * smoothstep(0.26, 0.80, luma(c));
}

float ceramicOf(vec3 c) {
  float hi = max(c.r, max(c.g, c.b));
  float lo = min(c.r, min(c.g, c.b));
  float neutral = 1.0 - smoothstep(0.06, 0.22, hi - lo);
  return neutral * smoothstep(0.38, 0.78, luma(c));
}

vec2 toArt(vec2 uv) {
  return vec2((uv.x * uImageSize.x - uArtPad) / 2400.0, uv.y);
}

vec2 toImage(vec2 screen) {
  vec2 uv = vec2(screen.x, 1.0 - screen.y);
  return (uv - 0.5) * uSpan + uCenter;
}

vec2 plateUv(vec2 uv) {
  return vec2((uv.x - uPlateRect.x) / uPlateRect.y, uv.y);
}

vec4 data(vec2 uv) {
  return texture(uData, uv);
}

vec2 parallax(vec2 uv, vec2 shift) {
  vec2 p = uv;
  for (int iteration = 0; iteration < 4; iteration++) {
    float depth = data(p).r;
    p = uv - shift * (depth - uFocus);
  }
  return p;
}

void main() {
  vec2 screen = vUv;
  vec2 base = toImage(screen);
  float t = uTime;

  vec2 edge = min(base, 1.0 - base);
  vec2 shift = uCamera * vec2(0.015, 0.010) * smoothstep(0.0, 0.05, edge.x) * smoothstep(0.0, 0.05, edge.y);

  vec2 fgUv = parallax(base, shift);
  vec2 bgUv = base - shift * (data(base).r * 0.35 - uFocus * 0.35);

  float matte = data(fgUv).g;
  float cut = data(bgUv).b;

  vec3 fg = texture(uPlate, plateUv(fgUv)).rgb;
  vec3 plateBg = texture(uPlate, plateUv(bgUv)).rgb;
  vec3 cleanBg = texture(uClean, bgUv).rgb;
  vec3 bg = mix(plateBg, cleanBg, cut);

  float apart = length((fgUv - bgUv) * uImageSize);
  float layered = smoothstep(0.25, 2.5, apart);
  float front = mix(1.0, matte, layered);
  vec3 color = mix(bg, fg, front);
  vec2 uv = mix(bgUv, fgUv, front);
  vec2 art = toArt(uv);

  vec3 glowLow = textureLod(uPlate, plateUv(uv), 4.5).rgb;
  vec3 glowWide = textureLod(uPlate, plateUv(uv), 6.5).rgb;

  float pulse = 0.5 + 0.5 * sin(t * 1.55);
  float slow = 0.5 + 0.5 * sin(t * 0.72 + 1.1);
  float wobble = pulse - 0.5;
  float drift = slow - 0.5;

  float violet = violetOf(color);
  float warm = warmOf(color);
  float ceramic = ceramicOf(color) * matte;

  // Chest miniature black-hole singularity: smooth relativistic Einstein-ring orbit + breathing core.
  vec2 coreVec = (art - SINGULARITY) * vec2(ASPECT, 1.0);
  float coreDist = length(coreVec);
  float coreAngle = atan2(coreVec.y, coreVec.x);
  float einsteinRing = 1.0 - smoothstep(0.008, 0.032, abs(coreDist - 0.020));
  float ringOrbit =
    pow(0.5 + 0.5 * cos(coreAngle - t * 0.95), 8.0) +
    pow(0.5 + 0.5 * cos(coreAngle - t * 0.95 + 3.14159), 14.0) * 0.65;
  float coreDisc = disc(art, SINGULARITY, 0.052, 0.022);
  float eyeDisc = disc(art, EYE, 0.022, 0.012);

  vec3 lit = color;
  lit += vec3(0.88, 0.70, 1.0) * eyeDisc * violet * (0.45 * wobble + 0.45 * uActive);
  lit += vec3(0.95, 0.78, 0.58) * einsteinRing * ringOrbit * (violet + warm * 0.6) * 0.72;
  lit += color * coreDisc * (violet + warm * 0.5) * (0.35 * wobble + 0.35 * uActive);

  // Sloping brass dependency-cascade rail on the right: sequential pulse traveling across violet prism cubes.
  float prismRailZone = box(art, vec4(0.71, 0.46, 0.99, 0.75), 0.03);
  float floorPrismZone = disc(art, vec2(0.312, 0.805), 0.038, 0.016) + disc(art, vec2(0.790, 0.815), 0.042, 0.018);
  float cascadeWave = pow(0.5 + 0.5 * sin(art.x * 26.0 + art.y * 12.0 - t * 1.45), 6.0);
  lit += vec3(0.78, 0.54, 1.0) * prismRailZone * violet * (0.28 + 0.55 * cascadeWave);
  lit += vec3(0.82, 0.58, 1.0) * clamp(floorPrismZone, 0.0, 1.0) * violet * (0.22 + 0.25 * pulse);

  // Subtle mipmapped bloom around violet accents and warm tungsten bench lamp.
  float lampDisc = disc(art, LAMP, 0.13, 0.06);
  float lampBreath = 0.08 * sin(t * 1.2) + 0.04 * sin(t * 2.7 + 0.9);
  lit += glowLow * violetOf(glowLow) * (coreDisc + eyeDisc + prismRailZone * 0.6) * 0.40 * (0.55 + wobble);
  lit += glowWide * warmOf(glowWide) * lampDisc * (0.20 + lampBreath);

  // Depth-gradient normals: pointer-driven matte porcelain & satin brass specular response.
  vec2 texel = 1.0 / uImageSize;
  float dx = data(uv + vec2(texel.x * 2.0, 0.0)).r - data(uv - vec2(texel.x * 2.0, 0.0)).r;
  float dy = data(uv + vec2(0.0, texel.y * 2.0)).r - data(uv - vec2(0.0, texel.y * 2.0)).r;
  vec3 normal = normalize(vec3(-dx * 55.0, dy * 55.0, 1.0));
  vec3 lightDir = normalize(vec3(uLight, 0.92));
  float spec = pow(max(dot(reflect(-lightDir, normal), vec3(0.0, 0.0, 1.0)), 0.0), 26.0);
  lit += vec3(0.96, 0.92, 0.86) * spec * ceramic * (0.24 + 0.30 * uActive);
  lit += vec3(1.0, 0.86, 0.58) * spec * warm * (1.0 - matte) * (0.22 + 0.25 * uActive);

  // Colossal 3x3 dark forged blades: calm metallic sheen traveling along the honed bevels.
  float edgeMag = smoothstep(0.012, 0.065, length(vec2(dx, dy)));
  float bladeBox = box(art, vec4(0.41, 0.68, 0.72, 0.93), 0.03);
  float bladeMask = bladeBox * matte * (1.0 - ceramic);
  float bladeWave = pow(0.5 + 0.5 * sin(art.x * 16.0 - art.y * 5.0 - t * 1.05), 18.0);
  lit += vec3(0.80, 0.75, 0.96) * bladeMask * edgeMag * bladeWave * 0.42;

  // Floating workshop dust motes catching overhead skylight and warm tungsten pools.
  vec3 motes = vec3(0.0);
  for (int layer = 0; layer < 3; layer++) {
    float fl = float(layer);
    float scale = 15.0 + fl * 9.0;
    vec2 p = screen * vec2(uResolution.x / uResolution.y, 1.0) * scale;
    p += uCamera * (1.8 + fl * 2.6);
    p.y -= t * (0.14 + fl * 0.09);
    p.x += sin(t * 0.25 + fl * 1.7) * 0.45;
    vec2 cell = floor(p);
    vec2 local = fract(p) - 0.5;
    float seed = hash(cell + fl * 31.0);
    if (seed > 0.90) {
      vec2 offset = vec2(hash(cell + 3.1), hash(cell + 7.7)) - 0.5;
      float d = length(local - offset * 0.7);
      float size = 0.035 + 0.045 * hash(cell + 1.9);
      float twinkle = 0.5 + 0.5 * sin(t * (0.9 + seed * 2.2) + seed * 37.0);
      vec3 tint = mix(vec3(0.95, 0.82, 0.58), vec3(0.76, 0.60, 1.0), step(0.965, seed));
      motes += tint * smoothstep(size, 0.0, d) * twinkle * (0.34 - fl * 0.08);
    }
  }
  lit += motes;

  lit = mix(color, lit, smoothstep(0.0, 1.0, uReveal));
  outColor = vec4(lit, 1.0);
}
`}});var ge={};H(ge,{createPlate:()=>_e});var Le=0.53,k=async(t)=>{let r=await fetch(t);if(!r.ok)throw new Error(`${t}: ${r.status}`);return createImageBitmap(await r.blob(),{premultiplyAlpha:"none"})},_e=async(t,r,a,e)=>{if(!await C())return;let n=1,d=()=>{let l=Math.min(window.devicePixelRatio,1.75)*n,g=Math.max(1,Math.round(t.clientWidth*l)),x=Math.max(1,Math.round(t.clientHeight*l));if(t.width!==g||t.height!==x)t.width=g,t.height=x};d();let[i,v,h,c]=await Promise.all([de(t,fe,{alpha:!1}),k(r.plate),k(r.clean),k(r.data)]);if(i===void 0)return;if(e.aborted){i.destroy();return}let m=r.plateRect,y=[c.width,c.height];for(let[l,g]of[["uClean",h],["uData",c],["uPlate",v]])i.setImage(l,g),g.close(),await i.idle();let b={x:0,y:0,active:0},u={x:0,y:0,active:0},S=performance.now(),R=0,E=!1,w=0,T=0,o=0,s=(l={})=>{d();let{span:g,center:x}=G(t.width,t.height,a()),q=(performance.now()-S)/1000,I=l.time??q,be=l.camera??[u.x+Math.sin(I*0.29)*0.2,u.y+Math.cos(I*0.21)*0.1];i.draw({uResolution:[t.width,t.height],uSpan:g,uCenter:x,uCamera:be,uLight:[u.x*1.4,-u.y*1.4+0.35],uTime:I,uReveal:l.reveal??Math.min(1,q/2.2),uFocus:Le,uActive:u.active,uImageSize:y,uArtPad:r.artPad,uPlateRect:m})},p=(l)=>{let g=o===0?0:l-o;if(o=l,g===0||g>250)return;if(T+=g,w+=1,w<8)return;let x=T/w;if(w=0,T=0,x>26)n=Math.max(0.45,n*0.8);else if(x<18)n=Math.min(1,n/0.8)},f=(l)=>{if(p(l),u.x+=(b.x-u.x)*0.05,u.y+=(b.y-u.y)*0.05,u.active+=(b.active-u.active)*0.06,s(),E)R=requestAnimationFrame(f)};if(window.matchMedia("(pointer: fine)").matches)window.addEventListener("pointermove",(l)=>{b.x=l.clientX/window.innerWidth*2-1,b.y=l.clientY/window.innerHeight*2-1,b.active=1},{passive:!0,signal:e}),document.addEventListener("pointerleave",()=>{b.active=0},{signal:e});return e.addEventListener("abort",()=>{E=!1,cancelAnimationFrame(R),i.destroy()},{once:!0}),s({reveal:0}),{backend:i.backend,render:s,start:()=>{if(E)return;E=!0,o=0,R=requestAnimationFrame(f)},stop:()=>{E=!1,cancelAnimationFrame(R)},setActive:(l)=>{b.active=l?1:0},setPlate:async(l,g)=>{let x=await k(l);i.setImage("uPlate",x),x.close(),m=g,await i.idle()}}};var ve=A(()=>{me();L();pe()});L();var _={width:2400,height:1028,pad:0},F={x:420,width:1560},ee="(max-width: 960px)";var Me=0.5,De=[0,1],Ce=[F.x/_.width,F.width/_.width],he=(t,r,a)=>{let e=t.querySelector("canvas"),n=t.querySelector("img"),d=t.querySelector("source[data-phone]");if(e===null||n===null||d===null)return;let i=t.querySelector("[data-plane='mid']"),v=t.querySelector("[data-plane='near']"),h=window.matchMedia("(min-width: 1200px)"),c=window.matchMedia(ee),m=()=>{let o=h.matches?0.5:c.matches?0.5:0.5;return{aspect:_.width/_.height,focusX:Me,targetX:o,zoom:1}},y=new Set(d.srcset.split(",").map((o)=>new URL(o.trim().split(" ")[0]??"",document.baseURI).href)),b=()=>y.has(n.currentSrc)?Ce:De,u={width:0,height:0},S=()=>{if(u.width===0||u.height===0)return;let{span:o,center:s}=G(u.width,u.height,m()),[p,f]=b(),P=o[0]/f,l=(s[0]-p)/f,g=P<1?Math.min(1,Math.max(0,(l-P/2)/(1-P))):0.5,x=o[1]<1?(s[1]-o[1]/2)/(1-o[1]):0.5;t.style.setProperty("--plate-position",`${(g*100).toFixed(2)}% ${(x*100).toFixed(2)}%`)},R=new ResizeObserver(([o])=>{if(o===void 0)return;u={width:o.contentRect.width,height:o.contentRect.height},S()});if(R.observe(t),r.addEventListener("abort",()=>R.disconnect(),{once:!0}),n.addEventListener("load",S,{signal:r}),window.matchMedia("(prefers-reduced-motion: reduce)").matches||new URLSearchParams(window.location.search).get("reducedMotion")==="1")return;if(window.matchMedia("(pointer: fine)").matches&&(v!==null||i!==null)){let o={x:0,y:0},s={x:0,y:0},p=0,f=()=>{if(s.x+=(o.x-s.x)*0.07,s.y+=(o.y-s.y)*0.07,i!==null)i.style.transform=`translate3d(${(-s.x*6).toFixed(2)}px, ${(-s.y*4).toFixed(2)}px, 0)`;if(v!==null)v.style.transform=`scale(1.06) translate3d(${(-s.x*24).toFixed(2)}px, ${(-s.y*14).toFixed(2)}px, 0)`;if(Math.abs(o.x-s.x)>0.002||Math.abs(o.y-s.y)>0.002)p=requestAnimationFrame(f);else p=0};window.addEventListener("pointermove",(P)=>{if(o.x=P.clientX/window.innerWidth*2-1,o.y=P.clientY/window.innerHeight*2-1,p===0)p=requestAnimationFrame(f)},{passive:!0,signal:r}),r.addEventListener("abort",()=>cancelAnimationFrame(p),{once:!0})}let w="",T=()=>{w=n.currentSrc;let o=w.endsWith(".avif");return{artPad:_.pad,plate:w,plateRect:b(),clean:o?a.cleanAvif:a.cleanWebp,data:a.data}};n.decode().catch(()=>{return}).then(async()=>{if(r.aborted||!await C())return;let{createPlate:o}=await Promise.resolve().then(() => (ve(),ge));return o(e,T(),m,r)}).then((o)=>{if(o===void 0){if(!r.aborted)e.remove();return}t.classList.add("is-live"),t.dataset.gpu=o.backend;let s=!0,p=()=>s&&document.visibilityState==="visible"?o.start():o.stop(),f=Promise.resolve(),P=()=>{let g=n.currentSrc,x=b();f=f.then(async()=>{if(g===w||!n.complete||r.aborted)return;w=g,await o.setPlate(g,x)}),f.catch(()=>{o.stop(),e.remove(),t.classList.remove("is-live")})};n.addEventListener("load",P,{signal:r}),P();let l=new IntersectionObserver(([g])=>{s=g?.isIntersecting??!1,p()});l.observe(t),r.addEventListener("abort",()=>l.disconnect(),{once:!0}),document.addEventListener("visibilitychange",p,{signal:r}),document.addEventListener("kazix:surface",(g)=>{o.setActive(g instanceof CustomEvent&&typeof g.detail==="string")},{signal:r})},()=>{e.remove()})};var X=document.querySelector("[data-plate]");if(X!==null){let t=new AbortController;he(X,t.signal,{cleanAvif:"./assets/clean.avif",cleanWebp:"./assets/clean.webp",data:"./assets/data.webp"}),window.addEventListener("beforeunload",()=>t.abort(),{once:!0});let r=Array.from(X.querySelectorAll("img")),a=Promise.all(r.map((e)=>new Promise((n)=>{if(e.complete&&e.naturalWidth>0){n();return}e.addEventListener("load",()=>n(),{once:!0}),e.addEventListener("error",()=>n(),{once:!0})})));Promise.all([a,document.fonts.ready]).then(()=>{requestAnimationFrame(()=>{requestAnimationFrame(()=>{document.body.id="screenshot-ready"})})})}

var xe=Object.defineProperty;var z=(t,r)=>{for(var a in r)xe(t,a,{get:r[a],enumerable:!0,configurable:!0,set:(e)=>r[a]=()=>e})};var T=(t,r)=>()=>(t&&(r=t(t=0)),r);var H,D,A,ye=async(t)=>{let r=t.createTexture({size:[1,1],format:"rgba8unorm",usage:A.renderAttachment|A.copySrc}),a=t.createBuffer({size:4,usage:D.mapRead|D.copyDst}),e=t.createCommandEncoder();e.beginRenderPass({colorAttachments:[{view:r.createView(),loadOp:"clear",clearValue:[1,0.5,0,1],storeOp:"store"}]}).end(),e.copyTextureToBuffer({texture:r},{buffer:a,bytesPerRow:256},[1,1]),t.queue.submit([e.finish()]);let n=await a.mapAsync(1).then(()=>Array.from(new Uint8Array(a.getMappedRange())),()=>[]);return r.destroy(),a.destroy(),n[0]===255&&n[1]===128&&n[2]===0&&n[3]===255},Y=async()=>{let t=Reflect.get(navigator,"gpu");if(typeof GPU==="undefined"||!(t instanceof GPU))return;let r=await t.requestAdapter({powerPreference:"low-power"}).catch(()=>null);if(r===null||r.info.isFallbackAdapter||H.test(r.info.description))return;return r.requestDevice().catch(()=>{return})},O,q,Z=async()=>{let t=await Y();if(t===void 0)return!1;if(await ye(t))return O=t,!0;return t.destroy(),!1},K=async()=>{if(!await(q??=Z()))return;let t=O;return O=void 0,t??Y()},$=()=>{let t=document.createElement("canvas").getContext("webgl2");if(t===null)return;let r=t.getExtension("WEBGL_debug_renderer_info"),a=String(t.getParameter(r===null?t.RENDERER:r.UNMASKED_RENDERER_WEBGL));return t.getExtension("WEBGL_lose_context")?.loseContext(),a},we=()=>new Promise((t)=>{if(typeof Worker==="undefined"||typeof OffscreenCanvas==="undefined"){t($());return}let r=URL.createObjectURL(new Blob([`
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
`],{type:"text/javascript"})),a=new Worker(r),e=(n)=>{URL.revokeObjectURL(r),t(n)};a.addEventListener("message",(n)=>e(typeof n.data==="string"?n.data:$())),a.addEventListener("error",()=>e($()))}),Pe,W=()=>Pe??=we().then((t)=>t!==void 0&&!H.test(t)),C=async()=>await(q??=Z())||await W(),J=(t)=>{let r=Reflect.get(globalThis,"scheduler"),a=typeof r==="object"&&r!==null?Reflect.get(r,"postTask"):void 0;if(typeof a==="function")return Promise.resolve(Reflect.apply(a,r,[()=>{return},{delay:t}])).then(()=>{return});return new Promise((e)=>setTimeout(e,t))};var L=T(()=>{H=/swiftshader|llvmpipe|softpipe|software/i,D={mapRead:1,copyDst:8,uniform:64},A={copySrc:1,copyDst:2,textureBinding:4,renderAttachment:16}});var B=(t,r,a)=>{let e=t/r,n=e>a.aspect?[1,a.aspect/e]:[e/a.aspect,1];n[0]/=a.zoom,n[1]/=a.zoom;let u=(v,p)=>Math.min(1-p/2,Math.max(p/2,v)),o=u(a.focusX-(a.targetX-0.5)*n[0],n[0]);return{span:n,center:[o,u(0.5,n[1])]}};var ee=`#version 300 es
in vec2 aPosition;
out vec2 vUv;
void main() {
  vUv = aPosition * 0.5 + 0.5;
  gl_Position = vec4(aPosition, 0.0, 1.0);
}
`,te=(t)=>["#version 300 es","precision highp float;",...t.textures.map((r)=>`uniform sampler2D ${r.name};`),...Object.entries(t.uniforms).map(([r,a])=>`uniform ${a} ${r};`),"in vec2 vUv;","out vec4 outColor;","float atan2(float y, float x) { return atan(y, x); }",t.body].join(`
`);var re=(t,r,a)=>{let e=t.createShader(r);if(e===null)throw new Error("WebGL cannot create a shader.");return t.shaderSource(e,a),t.compileShader(e),e},ne=(t,r,a)=>{let e=t.getContext("webgl2",{alpha:a.alpha,premultipliedAlpha:!0,antialias:!1,powerPreference:"high-performance"});if(e===null)throw new Error("WebGL 2 is not available.");e.getExtension("KHR_parallel_shader_compile");let n=e.createProgram();e.attachShader(n,re(e,e.VERTEX_SHADER,ee)),e.attachShader(n,re(e,e.FRAGMENT_SHADER,te(r))),e.bindAttribLocation(n,0,"aPosition"),e.linkProgram(n),e.bindBuffer(e.ARRAY_BUFFER,e.createBuffer()),e.bufferData(e.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),e.STATIC_DRAW),e.enableVertexAttribArray(0),e.vertexAttribPointer(0,2,e.FLOAT,!1,0,0);let u=new Map(r.textures.map((i,c)=>{let x=e.createTexture();return e.activeTexture(e.TEXTURE0+c),e.bindTexture(e.TEXTURE_2D,x),e.texParameteri(e.TEXTURE_2D,e.TEXTURE_WRAP_S,e.CLAMP_TO_EDGE),e.texParameteri(e.TEXTURE_2D,e.TEXTURE_WRAP_T,e.CLAMP_TO_EDGE),e.texParameteri(e.TEXTURE_2D,e.TEXTURE_MAG_FILTER,e.LINEAR),e.texParameteri(e.TEXTURE_2D,e.TEXTURE_MIN_FILTER,i.mipmaps?e.LINEAR_MIPMAP_LINEAR:e.LINEAR),[i.name,{handle:x,unit:c,mipmaps:i.mipmaps}]})),o=(i)=>{let c=u.get(i);if(c===void 0)throw new Error(`Shader has no texture "${i}".`);return e.activeTexture(e.TEXTURE0+c.unit),e.bindTexture(e.TEXTURE_2D,c.handle),c},v,p=()=>{if(v!==void 0)return v;if(e.getProgramParameter(n,e.LINK_STATUS)!==!0)throw new Error(e.getProgramInfoLog(n)??"WebGL program failed to link.");e.useProgram(n);for(let[i,{name:c}]of r.textures.entries())e.uniform1i(e.getUniformLocation(n,c),i);return v=new Map(Object.keys(r.uniforms).map((i)=>[i,e.getUniformLocation(n,i)])),v};return{backend:"webgl2",setImage:(i,c)=>{let x=o(i);if(e.texImage2D(e.TEXTURE_2D,0,e.RGBA,e.RGBA,e.UNSIGNED_BYTE,c),x.mipmaps)e.generateMipmap(e.TEXTURE_2D)},draw:(i)=>{let c=p();e.viewport(0,0,t.width,t.height);for(let[x,h]of Object.entries(i)){let g=c.get(x);if(g===void 0||g===null)continue;if(typeof h==="number")e.uniform1f(g,h);else e.uniform2f(g,h[0],h[1])}e.drawArrays(e.TRIANGLES,0,3)},idle:async()=>{let i=e.fenceSync(e.SYNC_GPU_COMMANDS_COMPLETE,0);if(i===null)return;e.flush();while(!e.isContextLost()&&e.getSyncParameter(i,e.SYNC_STATUS)!==e.SIGNALED)await J(4);e.deleteSync(i)},destroy:()=>{e.getExtension("WEBGL_lose_context")?.loseContext()}}};var ae=T(()=>{L()});var oe,G,_=(t)=>{let r=oe[t];if(r===void 0)throw new Error(`Unsupported shader type "${t}".`);return r},Ee=(t,r,a)=>{let e=a.split(",").map((o)=>o.trim().split(/\s+/)).filter((o)=>o.length===2),n=e.map(([o,v])=>`${v}_: ${_(o)}`).join(", "),u=e.map(([,o])=>`
  var ${o} = ${o}_;`).join("");return`fn ${r}(${n}) -> ${_(t)} {${u}`},Re=(t)=>{let r=t.body.lastIndexOf("void main() {"),a=t.body.lastIndexOf("}");if(r<0||a<r)throw new Error("Shader body must end with void main().");let e=`${t.body.slice(0,r)}fn shade(vUv: vec2f) -> vec4f {
  var outColor: vec4f;${t.body.slice(r+13,a)}  return outColor;
}
`,n=Object.keys(t.uniforms),u=new RegExp(`(?<![.\\w])(${n.join("|")})\\b`,"g"),o=e.replace(new RegExp(`^(${G}) (\\w+)\\(([^)]*)\\) \\{$`,"gm"),(v,p,i,c)=>Ee(p,i,c)).replace(new RegExp(`^const (${G}) (\\w+) =`,"gm"),(v,p,i)=>`const ${i}: ${_(p)} =`).replace(new RegExp(`\\b(${G}) (\\w+) =`,"g"),(v,p,i)=>`var ${i}: ${_(p)} =`).replace(new RegExp(`\\b(${G})\\(`,"g"),(v,p)=>`${_(p)}(`).replace(/\btextureLod\((\w+), /g,"textureSampleLevel($1, $1Sampler, ").replace(/\btexture\((\w+), /g,"textureSample($1, $1Sampler, ");return n.length===0?o:o.replace(u,"u.$1")},N=(t)=>Object.keys(t.uniforms),ie=(t)=>{let r=N(t),a=r.length===0?"":`struct Uniforms {
${r.map((n)=>`  @align(16) ${n}: ${_(t.uniforms[n]??"")},`).join(`
`)}
}
@group(0) @binding(0) var<uniform> u: Uniforms;
`,e=t.textures.map((n,u)=>`@group(0) @binding(${1+u*2}) var ${n.name}: texture_2d<f32>;
@group(0) @binding(${2+u*2}) var ${n.name}Sampler: sampler;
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
`};var se=T(()=>{oe={float:"f32",vec2:"vec2f",vec3:"vec3f",vec4:"vec4f",int:"i32"},G=Object.keys(oe).join("|")});var ce={};z(ce,{createWebgpuPass:()=>Ue});var X="rgba8unorm",Se=`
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
`,Te=(t,r)=>Math.floor(Math.log2(Math.max(t,r)))+1,Ae=async(t)=>{let r=t.createShaderModule({code:Se}),a=await t.createRenderPipelineAsync({layout:"auto",vertex:{module:r,entryPoint:"vertexMain"},fragment:{module:r,entryPoint:"fragmentMain",targets:[{format:X}]}}),e=t.createSampler({minFilter:"linear",magFilter:"linear"});return(n)=>{let u=t.createCommandEncoder();for(let o=1;o<n.mipLevelCount;o++){let v=t.createBindGroup({layout:a.getBindGroupLayout(0),entries:[{binding:0,resource:n.createView({baseMipLevel:o-1,mipLevelCount:1})},{binding:1,resource:e}]}),p=u.beginRenderPass({colorAttachments:[{view:n.createView({baseMipLevel:o,mipLevelCount:1}),loadOp:"clear",storeOp:"store"}]});p.setPipeline(a),p.setBindGroup(0,v),p.draw(3),p.end()}t.queue.submit([u.finish()])}},Ue=async(t,r,a,e)=>{let{queue:n}=e,u=navigator.gpu.getPreferredCanvasFormat(),o=e.createShaderModule({code:ie(r)}),[v,p]=await Promise.all([e.createRenderPipelineAsync({layout:"auto",vertex:{module:o,entryPoint:"vertexMain"},fragment:{module:o,entryPoint:"fragmentMain",targets:[{format:u}]}}),r.textures.some((m)=>m.mipmaps)?Ae(e):()=>{}]),i=N(r),c=new Float32Array(Math.max(1,i.length)*4),x=e.createBuffer({size:c.byteLength,usage:D.uniform|D.copyDst}),h=e.createSampler({minFilter:"linear",magFilter:"linear",mipmapFilter:"linear"}),g=e.createTexture({size:[1,1],format:X,usage:A.textureBinding}),P=new Map(r.textures.map((m)=>[m.name,{mipmaps:m.mipmaps,texture:g}])),S,s=t.getContext("webgpu");if(!(s instanceof GPUCanvasContext))throw new Error("Canvas has no WebGPU context.");s.configure({device:e,format:u,alphaMode:a.alpha?"premultiplied":"opaque"});let w=(m,d,b)=>{let l=P.get(m);if(l===void 0)throw new Error(`Shader has no texture "${m}".`);if(l.texture!==g&&l.texture.width===d&&l.texture.height===b)return l.texture;if(l.texture!==g)l.texture.destroy();return l.texture=e.createTexture({size:[d,b],format:X,mipLevelCount:l.mipmaps?Te(d,b):1,usage:A.textureBinding|A.copyDst|A.renderAttachment}),S=void 0,l.texture},E=()=>S??=e.createBindGroup({layout:v.getBindGroupLayout(0),entries:[...i.length===0?[]:[{binding:0,resource:{buffer:x}}],...r.textures.flatMap((m,d)=>[{binding:1+d*2,resource:(P.get(m.name)?.texture??g).createView()},{binding:2+d*2,resource:h}])]});return{backend:"webgpu",setImage:(m,d)=>{let b=w(m,d.width,d.height);if(n.copyExternalImageToTexture({source:d},{texture:b},[d.width,d.height]),b.mipLevelCount>1)p(b)},draw:(m)=>{for(let[l,U]of i.entries()){let f=m[U];if(f===void 0)continue;if(typeof f==="number")c[l*4]=f;else c.set(f,l*4)}n.writeBuffer(x,0,c);let d=e.createCommandEncoder(),b=d.beginRenderPass({colorAttachments:[{view:s.getCurrentTexture().createView(),loadOp:"clear",clearValue:[0,0,0,0],storeOp:"store"}]});b.setPipeline(v),b.setBindGroup(0,E()),b.draw(3),b.end(),n.submit([d.finish()])},idle:()=>n.onSubmittedWorkDone(),destroy:()=>{s.unconfigure(),e.destroy()}}};var le=T(()=>{L();se()});var ue=async(t,r,a)=>{let e=await K();if(e!==void 0){let{createWebgpuPass:n}=await Promise.resolve().then(() => (le(),ce)),u=await n(t,r,a,e).catch(()=>{return});if(u!==void 0)return u;e.destroy()}if(!await W())return;return ne(t,r,a)};var de=T(()=>{L();ae()});var me;var fe=T(()=>{me={uniforms:{uResolution:"vec2",uSpan:"vec2",uCenter:"vec2",uCamera:"vec2",uLight:"vec2",uTime:"float",uReveal:"float",uFocus:"float",uActive:"float",uImageSize:"vec2",uArtPad:"float",uPlateRect:"vec2"},textures:[{name:"uPlate",mipmaps:!0},{name:"uClean",mipmaps:!1},{name:"uData",mipmaps:!1}],body:`const float ASPECT = 2400.0 / 1028.0;
const vec2 EYE = vec2(0.5480, 0.3354);
const vec2 SINGULARITY = vec2(0.4699, 0.4567);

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

float fbm(vec2 p) {
  float value = 0.0;
  float amplitude = 0.5;
  for (int octave = 0; octave < 4; octave++) {
    value += amplitude * noise(p);
    p = p * 2.03 + vec2(17.1, 9.2);
    amplitude *= 0.5;
  }
  return value;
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
  return smoothstep(0.05, 0.24, magenta) * smoothstep(0.32, 0.75, c.b);
}

float goldOf(vec3 c) {
  float warm = (c.r - c.b) * smoothstep(-0.04, 0.14, c.g - c.b);
  return smoothstep(0.04, 0.24, warm) * smoothstep(0.22, 0.78, luma(c));
}

float ceramicOf(vec3 c) {
  float hi = max(c.r, max(c.g, c.b));
  float lo = min(c.r, min(c.g, c.b));
  float neutral = 1.0 - smoothstep(0.06, 0.22, hi - lo);
  return neutral * smoothstep(0.36, 0.76, luma(c));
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
  vec2 shift = uCamera * vec2(0.016, 0.011) * smoothstep(0.0, 0.05, edge.x) * smoothstep(0.0, 0.05, edge.y);

  vec2 artBase = toArt(base);
  float puddleZone = box(artBase, vec4(0.10, 0.74, 0.96, 1.02), 0.05);
  vec2 ripple = vec2(
    sin(artBase.y * 120.0 - t * 2.4 + artBase.x * 18.0),
    cos(artBase.x * 90.0 + t * 1.9)
  ) * 0.00055 * puddleZone;

  vec2 hazed = base + ripple;
  vec2 fgUv = parallax(hazed, shift);
  vec2 bgUv = hazed - shift * (data(hazed).r * 0.35 - uFocus * 0.35);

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

  float pulse = 0.5 + 0.5 * sin(t * 1.65);
  float slow = 0.5 + 0.5 * sin(t * 0.75 + 1.1);
  float wobble = pulse - 0.5;
  float drift = slow - 0.5;

  float violet = violetOf(color);
  float gold = goldOf(color);
  float ceramic = ceramicOf(color) * matte;

  // Chest miniature black-hole singularity: slow relativistic Einstein-ring sweep + calm core breathing.
  vec2 coreVec = (art - SINGULARITY) * vec2(ASPECT, 1.0);
  float coreDist = length(coreVec);
  float coreAngle = atan2(coreVec.y, coreVec.x);
  float einsteinRing = 1.0 - smoothstep(0.010, 0.036, abs(coreDist - 0.024));
  float ringOrbit =
    pow(0.5 + 0.5 * cos(coreAngle - t * 0.95), 8.0) +
    pow(0.5 + 0.5 * cos(coreAngle - t * 0.95 + 3.14159), 14.0) * 0.65;
  float coreDisc = disc(art, SINGULARITY, 0.055, 0.025);
  float eyeDisc = disc(art, EYE, 0.026, 0.014);

  vec3 lit = color;
  lit += vec3(0.88, 0.72, 1.0) * eyeDisc * violet * (0.45 * wobble + 0.45 * uActive);
  lit += vec3(0.95, 0.78, 0.52) * einsteinRing * ringOrbit * (gold + violet * 0.85) * 0.72;
  lit += color * coreDisc * (violet + gold * 0.7) * (0.38 * wobble + 0.35 * uActive);

  // Subtle mipmapped bloom around the violet optic slit and chest singularity.
  lit += glowLow * violetOf(glowLow) * (coreDisc + eyeDisc) * 0.42 * (0.5 + wobble);
  lit += glowWide * goldOf(glowWide) * coreDisc * 0.25 * (0.5 + drift);

  // Depth-gradient normals: pointer-driven wet ceramic specular + blade-rim Holtzman sheen.
  vec2 texel = 1.0 / uImageSize;
  float dx = data(uv + vec2(texel.x * 2.0, 0.0)).r - data(uv - vec2(texel.x * 2.0, 0.0)).r;
  float dy = data(uv + vec2(0.0, texel.y * 2.0)).r - data(uv - vec2(0.0, texel.y * 2.0)).r;
  vec3 normal = normalize(vec3(-dx * 55.0, dy * 55.0, 1.0));
  vec3 lightDir = normalize(vec3(uLight, 0.92));
  float spec = pow(max(dot(reflect(-lightDir, normal), vec3(0.0, 0.0, 1.0)), 0.0), 26.0);
  lit += vec3(0.95, 0.92, 0.86) * spec * ceramic * (0.28 + 0.32 * uActive);

  // Colossal 3x3 dark forged blades: calm edge sheen sweeping from forearm mounts toward tips.
  float edgeMag = smoothstep(0.012, 0.065, length(vec2(dx, dy)));
  float nearBlades = box(art, vec4(0.36, 0.56, 0.70, 0.89), 0.03);
  float farBlades = box(art, vec4(0.60, 0.50, 0.84, 0.86), 0.03);
  float bladeMask = clamp(nearBlades + farBlades, 0.0, 1.0) * matte * (1.0 - ceramic);
  float bladeWave = pow(0.5 + 0.5 * sin(art.x * 16.0 - art.y * 5.0 - t * 1.1), 18.0);
  lit += vec3(0.78, 0.72, 0.95) * bladeMask * edgeMag * bladeWave * 0.42;

  // Wet basalt puddle shimmer under the storm sunbreak.
  float floorMask = puddleZone * (1.0 - matte);
  float waterShimmer = 0.5 + 0.5 * sin(art.x * 42.0 + art.y * 110.0 - t * 1.8);
  lit += vec3(0.95, 0.84, 0.62) * floorMask * gold * waterShimmer * 0.14;

  // Low drifting courtyard mist behind the stalking predator.
  vec2 mistUv = screen * vec2(uResolution.x / uResolution.y, 1.0);
  float mistZone = box(art, vec4(0.0, 0.52, 0.98, 0.96), 0.08);
  float mist = fbm(mistUv * 2.1 + vec2(t * 0.035, -t * 0.025));
  mist = smoothstep(0.46, 0.90, mist + fbm(mistUv * 4.4 - vec2(t * 0.05, 0.0)) * 0.3);
  lit += vec3(0.58, 0.63, 0.66) * mist * mistZone * (1.0 - matte * 0.86) * 0.13;

  // Two parallax layers of fine diagonal storm rain matching the photograph's 14-degree rain slant.
  float rain = 0.0;
  for (int layer = 0; layer < 2; layer++) {
    float fl = float(layer);
    vec2 rp = screen * vec2(uResolution.x / uResolution.y, 1.0);
    rp += uCamera * (0.04 + fl * 0.05);
    vec2 slant = vec2(rp.x + rp.y * 0.24, rp.y - rp.x * 0.24);
    vec2 grid = slant * vec2(58.0 + fl * 32.0, 4.2 + fl * 2.2);
    grid.y += t * (6.2 + fl * 2.8);
    vec2 cell = floor(grid);
    vec2 local = fract(grid);
    float seed = hash(cell + fl * 47.0);
    if (seed > 0.84) {
      float offset = 0.2 + 0.6 * hash(cell + 11.3);
      float streakX = 1.0 - smoothstep(0.0, 0.065, abs(local.x - offset));
      float streakY = smoothstep(0.0, 0.25, local.y) * (1.0 - smoothstep(0.65, 1.0, local.y));
      rain += streakX * streakY * (0.14 - fl * 0.04);
    }
  }
  lit += vec3(0.76, 0.80, 0.84) * rain;

  lit = mix(color, lit, smoothstep(0.0, 1.0, uReveal));
  outColor = vec4(lit, 1.0);
}
`}});var pe={};z(pe,{createPlate:()=>Me});var Le=0.58,k=async(t)=>{let r=await fetch(t);if(!r.ok)throw new Error(`${t}: ${r.status}`);return createImageBitmap(await r.blob(),{premultiplyAlpha:"none"})},Me=async(t,r,a,e)=>{if(!await C())return;let n=1,u=()=>{let f=Math.min(window.devicePixelRatio,1.75)*n,y=Math.max(1,Math.round(t.clientWidth*f)),R=Math.max(1,Math.round(t.clientHeight*f));if(t.width!==y||t.height!==R)t.width=y,t.height=R};u();let[o,v,p,i]=await Promise.all([ue(t,me,{alpha:!1}),k(r.plate),k(r.clean),k(r.data)]);if(o===void 0)return;if(e.aborted){o.destroy();return}let c=r.plateRect,x=[i.width,i.height];for(let[f,y]of[["uClean",p],["uData",i],["uPlate",v]])o.setImage(f,y),y.close(),await o.idle();let h={x:0,y:0,active:0},g={x:0,y:0,active:0},P=performance.now(),S=0,s=!1,w=0,E=0,m=0,d=(f={})=>{u();let{span:y,center:R}=B(t.width,t.height,a()),j=(performance.now()-P)/1000,I=f.time??j,he=f.camera??[g.x+Math.sin(I*0.29)*0.2,g.y+Math.cos(I*0.21)*0.1];o.draw({uResolution:[t.width,t.height],uSpan:y,uCenter:R,uCamera:he,uLight:[g.x*1.4,-g.y*1.4+0.35],uTime:I,uReveal:f.reveal??Math.min(1,j/2.2),uFocus:Le,uActive:g.active,uImageSize:x,uArtPad:r.artPad,uPlateRect:c})},b=(f)=>{let y=m===0?0:f-m;if(m=f,y===0||y>250)return;if(E+=y,w+=1,w<8)return;let R=E/w;if(w=0,E=0,R>26)n=Math.max(0.45,n*0.8);else if(R<18)n=Math.min(1,n/0.8)},l=(f)=>{if(b(f),g.x+=(h.x-g.x)*0.05,g.y+=(h.y-g.y)*0.05,g.active+=(h.active-g.active)*0.06,d(),s)S=requestAnimationFrame(l)};if(window.matchMedia("(pointer: fine)").matches)window.addEventListener("pointermove",(f)=>{h.x=f.clientX/window.innerWidth*2-1,h.y=f.clientY/window.innerHeight*2-1,h.active=1},{passive:!0,signal:e}),document.addEventListener("pointerleave",()=>{h.active=0},{signal:e});return e.addEventListener("abort",()=>{s=!1,cancelAnimationFrame(S),o.destroy()},{once:!0}),d({reveal:0}),{backend:o.backend,render:d,start:()=>{if(s)return;s=!0,m=0,S=requestAnimationFrame(l)},stop:()=>{s=!1,cancelAnimationFrame(S)},setActive:(f)=>{h.active=f?1:0},setPlate:async(f,y)=>{let R=await k(f);o.setImage("uPlate",R),R.close(),c=y,await o.idle()}}};var ge=T(()=>{de();L();fe()});L();var M={width:2400,height:1028,pad:0},F={x:420,width:1560},Q="(max-width: 960px)";var _e=0.5,De=[0,1],Ce=[F.x/M.width,F.width/M.width],ve=(t,r,a)=>{let e=t.querySelector("canvas"),n=t.querySelector("img"),u=t.querySelector("source[data-phone]");if(e===null||n===null||u===null)return;let o=window.matchMedia("(min-width: 1200px)"),v=window.matchMedia(Q),p=()=>{let s=o.matches?0.52:v.matches?0.5:0.5;return{aspect:M.width/M.height,focusX:_e,targetX:s,zoom:1}},i=new Set(u.srcset.split(",").map((s)=>new URL(s.trim().split(" ")[0]??"",document.baseURI).href)),c=()=>i.has(n.currentSrc)?Ce:De,x={width:0,height:0},h=()=>{if(x.width===0||x.height===0)return;let{span:s,center:w}=B(x.width,x.height,p()),[E,m]=c(),d=s[0]/m,b=(w[0]-E)/m,l=d<1?Math.min(1,Math.max(0,(b-d/2)/(1-d))):0.5,U=s[1]<1?(w[1]-s[1]/2)/(1-s[1]):0.5;t.style.setProperty("--plate-position",`${(l*100).toFixed(2)}% ${(U*100).toFixed(2)}%`)},g=new ResizeObserver(([s])=>{if(s===void 0)return;x={width:s.contentRect.width,height:s.contentRect.height},h()});if(g.observe(t),r.addEventListener("abort",()=>g.disconnect(),{once:!0}),n.addEventListener("load",h,{signal:r}),window.matchMedia("(prefers-reduced-motion: reduce)").matches)return;let P="",S=()=>{P=n.currentSrc;let s=P.endsWith(".avif");return{artPad:M.pad,plate:P,plateRect:c(),clean:s?a.cleanAvif:a.cleanWebp,data:a.data}};n.decode().catch(()=>{return}).then(async()=>{if(r.aborted||!await C())return;let{createPlate:s}=await Promise.resolve().then(() => (ge(),pe));return s(e,S(),p,r)}).then((s)=>{if(s===void 0){if(!r.aborted)e.remove();return}t.classList.add("is-live"),t.dataset.gpu=s.backend;let w=!0,E=()=>w&&document.visibilityState==="visible"?s.start():s.stop(),m=Promise.resolve(),d=()=>{let l=n.currentSrc,U=c();m=m.then(async()=>{if(l===P||!n.complete||r.aborted)return;P=l,await s.setPlate(l,U)}),m.catch(()=>{s.stop(),e.remove(),t.classList.remove("is-live")})};n.addEventListener("load",d,{signal:r}),d();let b=new IntersectionObserver(([l])=>{w=l?.isIntersecting??!1,E()});b.observe(t),r.addEventListener("abort",()=>b.disconnect(),{once:!0}),document.addEventListener("visibilitychange",E,{signal:r}),document.addEventListener("kazix:surface",(l)=>{s.setActive(l instanceof CustomEvent&&typeof l.detail==="string")},{signal:r})},()=>{e.remove()})};var be=document.querySelector("[data-plate]");if(be!==null){let t=new AbortController;ve(be,t.signal,{cleanAvif:"./assets/clean.avif",cleanWebp:"./assets/clean.webp",data:"./assets/data.webp"}),window.addEventListener("beforeunload",()=>t.abort(),{once:!0})}

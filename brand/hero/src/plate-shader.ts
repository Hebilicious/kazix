import type { ShaderSource } from "./gpu/shader.ts";

export const plateShader: ShaderSource = {
  uniforms: {
    uResolution: "vec2",
    uSpan: "vec2",
    uCenter: "vec2",
    uCamera: "vec2",
    uLight: "vec2",
    uTime: "float",
    uReveal: "float",
    uFocus: "float",
    uActive: "float",
    uImageSize: "vec2",
    uArtPad: "float",
    uPlateRect: "vec2",
  },
  textures: [
    { name: "uPlate", mipmaps: true },
    { name: "uClean", mipmaps: false },
    { name: "uData", mipmaps: false },
  ],
  body: `const float ASPECT = 2400.0 / 1028.0;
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
`,
};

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
`,
};

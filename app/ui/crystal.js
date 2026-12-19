/* Ultron's core: a crystal ball of red plasma drawn with WebGL2.
 *
 * The look is based on the <CrystalizedBall /> component from React Bits
 * (https://reactbits.dev, by David Haz): presets, colour palette, dust layout
 * and the rim strands come from it. This is a plain-JavaScript version with no
 * React and no library, so it runs offline inside the Ultron window.
 *
 * It reacts to Ultron's state (read from the classes on <body>):
 *   idle       slow hum, dust rising
 *   thinking   faster, more crackle and sparks
 *   listening  the rim flares with your microphone level
 *   speaking   the rim flares and heats with Ultron's voice
 *   locked     dim and slow
 * It stops drawing while the dashboard is hidden (top-bar mode) to save the
 * laptop's integrated graphics.
 */
(function () {
  "use strict";

  const PRESETS = {
    plasma:  { color: "#F25BD0", strands: 6, crackle: 0.85, flares: 0.65, glow: 0.9, sparks: 0.6, particleCount: 15000, fill: 0.5, motion: "rise", particleShape: "square", depth: 0.6, sway: 0.5, twinkle: 0.5, haze: 0.7, dustSpeed: 1 },
    aurora:  { color: "#5CFFC8", strands: 5, crackle: 0.6, flares: 0.5, glow: 0.8, sparks: 0.45, particleCount: 15000, fill: 0.5, motion: "rise", particleShape: "square", depth: 0.6, sway: 0.5, twinkle: 0.5, haze: 0.7, dustSpeed: 1 },
    nebula:  { color: "#9478FF", strands: 6, crackle: 1, flares: 0.5, glow: 0.9, sparks: 0.6, particleCount: 18000, fill: 0.45, motion: "rise", particleShape: "square", depth: 0.5, sway: 0.4, twinkle: 0.6, haze: 0.8, dustSpeed: 1.2 },
    ember:   { color: "#FF8A2A", strands: 5, crackle: 0.9, flares: 0.8, glow: 1, sparks: 0.8, particleCount: 12000, fill: 0.35, motion: "rise", particleShape: "round", depth: 0.7, sway: 0.3, twinkle: 0.7, haze: 0.9, dustSpeed: 1.6 },
    frost:   { color: "#BFE6FF", strands: 3, crackle: 0.3, flares: 0.3, glow: 0.6, sparks: 0.2, particleCount: 16000, fill: 0.6, motion: "fall", particleShape: "round", depth: 0.8, sway: 0.4, twinkle: 0.4, haze: 0.5, dustSpeed: 0.7 },
    solar:   { color: "#FFD36E", strands: 6, crackle: 0.7, flares: 1, glow: 1.1, sparks: 0.5, particleCount: 15000, fill: 0.55, motion: "orbit", particleShape: "square", depth: 0.6, sway: 0.7, twinkle: 0.5, haze: 0.8, dustSpeed: 1 },
    eclipse: { color: "#FFFFFF", strands: 4, crackle: 0.5, flares: 0.4, glow: 0.7, sparks: 0.35, particleCount: 14000, fill: 0.5, motion: "drift", particleShape: "square", depth: 0.7, sway: 0.5, twinkle: 0.5, haze: 0.5, dustSpeed: 0.8 },
    abyss:   { color: "#3F7BFF", strands: 5, crackle: 0.55, flares: 0.6, glow: 0.9, sparks: 0.4, particleCount: 20000, fill: 0.8, motion: "orbit", particleShape: "round", depth: 0.8, sway: 0.8, twinkle: 0.5, haze: 0.6, dustSpeed: 0.9 },
  };

  /* Ultron's look: the plasma preset in Ultron red. */
  const ULTRON = { preset: "plasma", color: "#e61d1d", size: 0.7, crackle: 0.85, fill: 0.5 };

  const MOTIONS = { rise: 0, fall: 1, drift: 2, orbit: 3 };
  const MAX_STRANDS = 8;
  const MAX_ARCS = 4;
  const STATE_WIDTH = 256;
  const PIXEL_BUDGET = 2.2e6;      // lower than the original: integrated graphics
  const INTRO_SECONDS = 2.2;
  const WHITE = [1, 1, 1];
  const BLACK = [0, 0, 0];

  /* ---------------------------------------------------------------- colour */
  const clamp = (v, a, b) => Math.min(Math.max(v, a), b);
  const smooth = (e0, e1, v) => { const t = clamp((v - e0) / (e1 - e0), 0, 1); return t * t * (3 - 2 * t); };
  const easeOut = (t) => 1 - Math.pow(1 - t, 3);
  const mixColor = (a, b, t) => a.map((v, i) => v + (b[i] - v) * t);
  const lerp = (a, b, t) => a + (b - a) * t;

  function parseColor(value) {
    const n = parseInt(value.replace("#", ""), 16);
    return [((n >> 16) & 255) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
  }
  const toLinear = (c) => (c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4));
  const toGamma = (c) => (c <= 0.0031308 ? c * 12.92 : 1.055 * Math.pow(c, 1 / 2.4) - 0.055);
  function toOklab(rgb) {
    const [r, g, b] = rgb.map(toLinear);
    const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
      1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
      0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
  }
  function fromOklab([L, a, b]) {
    const l = Math.pow(L + 0.3963377774 * a + 0.2158037573 * b, 3);
    const m = Math.pow(L - 0.1055613458 * a - 0.0638541728 * b, 3);
    const s = Math.pow(L - 0.0894841775 * a - 1.291485548 * b, 3);
    return [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
      -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
      -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s].map((v) => clamp(toGamma(clamp(v, 0, 1)), 0, 1));
  }
  const blend = (a, b, t) => fromOklab(mixColor(toOklab(a), toOklab(b), t));
  function shift(rgb, hue, lightness, chroma) {
    const [L, a, b] = toOklab(rgb);
    const c = Math.hypot(a, b) * chroma;
    const h = Math.atan2(b, a) + (hue * Math.PI) / 180;
    return fromOklab([clamp(L + lightness, 0, 1), c * Math.cos(h), c * Math.sin(h)]);
  }
  function buildPalette(color) {
    return {
      rim: color,
      rimHot: mixColor(color, WHITE, 0.72),
      rimMid: mixColor(color, BLACK, 0.15),
      rimDeep: mixColor(color, BLACK, 0.45),
      spark: mixColor(color, WHITE, 0.45),
      sparkGlow: shift(color, 0, -0.15, 1),
      haze: mixColor(color, BLACK, 0.6),
      edge: shift(color, 0, -0.3, 0.9),
      tones: [
        shift(color, 0, -0.06, 1),
        shift(color, 16, -0.02, 1),
        shift(color, -16, -0.12, 1.05),
        shift(blend(color, WHITE, 0.25), 0, 0.04, 1),
        blend(color, WHITE, 0.7),
      ],
    };
  }

  /* ---------------------------------------------------------------- data */
  function seeded(start) {
    let state = start >>> 0;
    return () => {
      state = (state + 0x6d2b79f5) >>> 0;
      let t = state;
      t = Math.imul(t ^ (t >>> 15), t | 1);
      t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  function buildStrands() {
    const random = seeded(99);
    const bands = [[6, 12, 0.6, 1.6], [18, 34, 1.5, 3.5], [40, 70, 3, 7], [80, 130, 6, 12]];
    const d = { harmonics: [], rates: [], phases: [], flareHarmonics: [], flareRates: [], flarePhases: [] };
    for (let s = 0; s < MAX_STRANDS; s++) {
      bands.forEach(([low, high, slow, fast]) => {
        d.harmonics.push(Math.round(low + random() * (high - low)));
        d.rates.push((slow + random() * (fast - slow)) * (random() < 0.5 ? -1 : 1));
        d.phases.push(random() * Math.PI * 2);
      });
      for (let j = 0; j < 3; j++) {
        d.flareHarmonics.push(4 + Math.floor(random() * 6));
        d.flareRates.push((0.4 + random() * 0.8) * (random() < 0.5 ? -1 : 1));
        d.flarePhases.push(random() * Math.PI * 2);
      }
      const lead = s === 0;
      d.flareHarmonics.push(lead ? 0.75 : 0.95 + random() * 0.3);
      d.flareRates.push(lead ? 1.15 : 0.8 + random() * 0.2);
      d.flarePhases.push(lead ? 1 : 0.7 + random() * 0.25);
    }
    for (const k in d) d[k] = new Float32Array(d[k]);
    return d;
  }

  function buildDust(count) {
    const random = seeded(1337);
    const home = new Float32Array(count * 4);
    const seed = new Float32Array(count * 4);
    let k = 0, guard = 0;
    while (k < count && guard < count * 80) {
      guard++;
      let x, y, tone;
      if (random() < 0.28) {
        const angle = random() * Math.PI * 2;
        const radius = 0.87 + Math.sqrt(random()) * 0.105;
        x = Math.cos(angle) * radius; y = Math.sin(angle) * radius;
        if (random() > smooth(-0.6, 0.3, -y)) continue;
        const q = random();
        tone = q < 0.5 ? 3 : q < 0.8 ? 2 : 1;
      } else {
        x = random() * 2 - 1; y = random() * 2 - 1;
        const radius = Math.hypot(x, y);
        if (radius > 0.975) continue;
        const bowl = Math.pow(smooth(-0.25, 0.85, -y), 1.3);
        const band = smooth(0.66, 0.96, radius) * smooth(-0.7, 0.3, -y);
        const weight = Math.max(bowl, band * 0.9);
        if (random() > 0.012 + 0.988 * weight) continue;
        if (weight < 0.12) tone = 4;
        else { const q = random(); tone = q < 0.32 ? 0 : q < 0.52 ? 1 : q < 0.8 ? 2 : 3; }
      }
      const chord = Math.sqrt(Math.max(0, 0.95 - x * x - y * y));
      home.set([x, y, (random() * 2 - 1) * chord, tone], k * 4);
      seed.set([tone === 4 ? 1.8 : random() < 0.22 ? 2.1 : 1.3, random(), 2.5 + random() * 3.5, 0.16 + random() * 0.26], k * 4);
      k++;
    }
    return { home: home.subarray(0, k * 4), seed: seed.subarray(0, k * 4), count: k };
  }

  /* ---------------------------------------------------------------- shaders */
  const HASH = `
uint scramble(uint v) {
  v = v * 747796405u + 2891336453u;
  uint w = ((v >> ((v >> 28u) + 4u)) ^ v) * 277803737u;
  return (w >> 22u) ^ w;
}
float random(uint v) { return float(scramble(v)) * (1.0 / 4294967295.0); }
`;

  const FIELD_VS = `#version 300 es
in vec2 position;
void main() { gl_Position = vec4(position, 0.0, 1.0); }
`;

  const FIELD_FS = `#version 300 es
precision highp float;
uniform vec2 uCenter;
uniform vec2 uView;
uniform float uRadius, uDpr, uLine, uTime, uFrame, uBins, uStrands, uCrackle, uFlares, uGlow, uHaze, uFill;
uniform float uPresence, uUnfold, uBloom, uInside;
uniform vec3 uRim, uRimHot, uRimMid, uRimDeep, uSpark, uSparkGlow, uHazeColor, uEdgeColor;
uniform vec4 uHeat;
uniform vec4 uHarmonics[8];
uniform vec4 uRates[8];
uniform vec4 uPhases[8];
uniform vec4 uFlareHarmonics[8];
uniform vec4 uFlareRates[8];
uniform vec4 uFlarePhases[8];
uniform vec4 uArcs[4];
out vec4 fragColor;
${HASH}
const float PI = 3.14159265;
const float TAU = 6.28318531;
const vec4 AMPS = vec4(0.35, 0.3, 0.22, 0.13);

float bell(float d, float w) { float x = d / w; return exp(-x * x); }
float seg(vec2 p, vec2 a, vec2 b) {
  vec2 pa = p - a, ba = b - a;
  float h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-5), 0.0, 1.0);
  return length(pa - ba * h);
}
float pool(vec2 q) {
  float t = length(q - vec2(0.0, mix(-1.0, -0.66, uFill))) / mix(0.8, 1.35, uFill);
  return t < 0.6 ? mix(0.5, 0.22, t / 0.6) : mix(0.22, 0.0, clamp((t - 0.6) / 0.4, 0.0, 1.0));
}

void main() {
  vec2 p = gl_FragCoord.xy / uDpr - uCenter;
  float r = length(p);
  float R = uRadius;
  float theta = atan(p.y, p.x);
  float lift = p.y / max(r, 1e-3);
  float topDim = 1.0 - 0.35 * pow(max(lift, 0.0), 1.5);
  vec3 col = vec3(0.0);
  uint frame = uint(uFrame);

  // glow pooled inside the glass
  if (r < R) {
    vec2 q = p / R;
    float chord = sqrt(max(1.0 - dot(q, q), 0.0));
    col += uHazeColor * pool(q) * (0.55 + 0.45 * chord) * uHaze * uInside;
    float e = length(q - vec2(0.0, 0.2)) / 1.2;
    col += uEdgeColor * 0.5 * pow(smoothstep(0.62, 1.0, e), 1.4) * uInside * (0.5 + 0.5 * uHaze);
  }

  // halo around the rim
  float dr = r - R;
  float halo = 1.0 - smoothstep(R * 0.05, R * 0.105, abs(dr - R * 0.0213));
  col += uRimDeep * 0.18 * halo * topDim * uGlow * uBloom;
  col += uRim * 0.12 * bell(dr + R * 0.0383, R * 0.032) * uGlow * uBloom;
  col += uRim * 0.32 * bell(dr, max(R * 0.0117, uLine)) * uPresence * uUnfold;

  float delta = mod(theta - uHeat.x + PI, TAU) - PI;
  float heat = uHeat.z * uHeat.y * exp(-delta * delta / 0.3);
  float crackle = uCrackle + heat * 0.9;
  float amp = R * 0.016 * (0.3 + 1.4 * crackle) * uUnfold;
  float jitterAmp = R * 0.0048 * (0.3 + 1.4 * uCrackle) * uUnfold * (1.0 + heat * 0.3);
  float flareAmp = R * 0.064 * (0.4 + 1.2 * crackle) * uFlares * 1.6 * uUnfold;
  float flare = 0.0;

  // braided electric strands + flares licking outward
  if (abs(dr) < amp * 2.0 + flareAmp * 3.0 + R * 0.3) {
    float stepA = TAU / uBins;
    float binPos = (theta + PI) / stepA;
    float bin0 = floor(binPos);
    float binF = binPos - bin0;
    float th0 = bin0 * stepA - PI;
    float th1 = th0 + stepA;
    uint b0 = uint(mod(bin0, uBins));
    uint b1 = uint(mod(bin0 + 1.0, uBins));
    float gain = min(1.0, 2.4 / max(uStrands, 1.0));
    for (int k = 0; k < 8; k++) {
      if (float(k) >= uStrands) break;
      vec4 m = uHarmonics[k];
      vec4 lead = uRates[k] * uTime + uPhases[k];
      float wave0 = dot(AMPS, sin(m * th0 + lead));
      float wave1 = dot(AMPS, sin(m * th1 + lead));
      uint salt = uint(k) * 1013u + frame * 7919u;
      vec4 shape = uFlareHarmonics[k];
      vec4 look = uFlareRates[k];
      vec4 tone = uFlarePhases[k];
      float a = amp * shape.w;
      float off0 = a * wave0 + jitterAmp * (random(b0 + salt) - 0.5);
      float off1 = a * wave1 + jitterAmp * (random(b1 + salt) - 0.5);
      float rc = R + mix(off0, off1, binF);
      float grade = (off1 - off0) / (stepA * max(r, 1.0));
      float d = abs(r - rc) * inversesqrt(1.0 + grade * grade);
      float swell = 0.8 + 0.4 * (0.5 + 0.5 * sin(3.0 * theta + uTime * 0.7 + tone.x * 1.7));
      float width = uLine * look.w * swell * (1.0 + heat * 0.25);
      float core = exp(-d * d / (width * width));
      float sheath = exp(-d * d / (width * width * 3.0));
      float bright = tone.w * (1.0 + heat * 0.45) * uPresence;
      col += (uRimHot * core * 0.8 + uRim * sheath * 0.32) * bright * gain * 1.6;

      vec3 fw = sin(shape.xyz * theta + look.xyz * uTime + tone.xyz);
      float f = max(dot(fw, vec3(0.5, 0.32, 0.22)), 0.0);
      f = f * f * (1.0 + heat);
      float o = r - rc;
      if (o > 0.0) flare += f * bright * gain * exp(-o / max(flareAmp * (0.35 + f), 1e-3));
    }
  }
  col += mix(uRimDeep, uRim, 0.7) * flare * 0.75 * uGlow * topDim;

  // small arcs discharging along the inside of the rim
  for (int i = 0; i < 4; i++) {
    vec4 arc = uArcs[i];
    if (arc.z <= 0.0 || arc.z >= 1.0) continue;
    float da = mod(theta - arc.x + PI, TAU) - PI;
    if (abs(da) > arc.y * 0.6 + 0.08 || r > R * 1.03 || r < R * 0.78) continue;
    float fade = (1.0 - arc.z) * (1.0 - arc.z);
    uint base = uint(arc.w * 100000.0) + (frame / 3u) * 977u;
    vec2 prev = vec2(0.0);
    float dmin = 1e9;
    for (int j = 0; j <= 5; j++) {
      float s = float(j) / 5.0;
      float ang = arc.x + (s - 0.5) * arc.y;
      float jit = (j == 0 || j == 5) ? 0.0 : random(base + uint(j) * 31u) - 0.5;
      float rad = R * (0.985 - 0.09 * sin(PI * s) + 0.05 * jit);
      vec2 pt = rad * vec2(cos(ang), sin(ang));
      if (j > 0) dmin = min(dmin, seg(p, prev, pt));
      prev = pt;
    }
    float w = uLine * 0.9;
    col += (uSpark * exp(-dmin * dmin / (w * w)) * 1.4 + uSparkGlow * 0.4 * exp(-dmin * dmin / (w * w * 18.0))) * fade;
  }

  // fade out before the canvas edge so flares never show a hard border
  float edgeDist = min(uView.x * 0.5 - abs(p.x), uView.y * 0.5 - abs(p.y));
  col *= smoothstep(0.0, R * 0.3, edgeDist);

  fragColor = vec4(col, clamp(max(col.r, max(col.g, col.b)), 0.0, 1.0));
}
`;

  const DUST_VS = `#version 300 es
precision highp float;
in vec4 aHome;
in vec4 aSeed;
uniform vec2 uView;
uniform vec2 uCenter;
uniform float uRadius, uDpr, uDepth, uTwinkle, uIntro, uPointScale, uLevel;
uniform float uDustTime;
uniform vec2 uTurn;
uniform float uMotion;
uniform float uFill;
uniform vec3 uTones[5];
out vec3 vColor;
out float vAlpha;
${HASH}
vec3 settle(vec3 p, out float spread) {
  float bend = exp2((0.5 - uFill) * 1.8);
  float h = clamp((p.y + 1.0) * 0.5, 0.0, 1.0);
  float y = 2.0 * pow(h, bend) - 1.0;
  float from = sqrt(max(1.0 - p.y * p.y, 1e-4));
  float to = sqrt(max(1.0 - y * y, 0.0));
  spread = clamp(bend * pow(max(h, 1e-3), bend - 1.0) * to / from, 0.25, 1.0);
  return vec3(p.xz * (to / from), y).xzy;
}
vec3 drift(vec4 home, vec4 seed, uint id, out float life, out float spread) {
  vec3 p = settle(home.xyz, spread);
  float t = uDustTime;
  float u = fract(t / seed.z + seed.y);
  life = sin(3.14159265 * u);
  float travel = seed.w;
  if (uMotion < 0.5) {
    p.y += travel * (u - 0.5);
  } else if (uMotion < 1.5) {
    p.y -= travel * (u - 0.5);
  } else if (uMotion < 2.5) {
    p += 0.045 * vec3(
      sin(t * 0.37 + seed.y * 17.0) + 0.5 * sin(t * 0.83 + seed.z * 5.0),
      sin(t * 0.29 + seed.z * 11.0) + 0.5 * sin(t * 0.61 + seed.w * 7.0),
      sin(t * 0.33 + seed.w * 23.0));
  } else {
    float loop = t * (0.6 + 0.9 * random(id * 7u + 3u)) * (random(id * 7u + 10u) < 0.5 ? -1.0 : 1.0) + seed.y * 6.2831853;
    p.xy += (0.025 + 0.05 * random(id * 7u + 16u)) * vec2(cos(loop), sin(loop));
  }
  float wobble = 0.002 + 0.006 * random(id * 7u + 1u);
  float w1 = 0.8 + 2.4 * random(id * 7u + 2u);
  float w2 = 0.8 + 2.4 * random(id * 7u + 4u);
  p += wobble * vec3(sin(t * w1 + seed.y * 40.0), cos(t * w2 + seed.z * 30.0), sin(t * (w1 + w2) * 0.5 + seed.w * 20.0));
  float cy = cos(uTurn.x), sy = sin(uTurn.x);
  p.xz = mat2(cy, -sy, sy, cy) * p.xz;
  float cx = cos(uTurn.y), sx = sin(uTurn.y);
  p.yz = mat2(cx, -sx, sx, cx) * p.yz;
  return p;
}
void main() {
  uint id = uint(gl_VertexID);
  float life, spread;
  vec3 p = drift(aHome, aSeed, id, life, spread);
  float len = length(p.xy);
  if (len > 0.965) p.xy *= 0.965 / len;
  vec2 css = uCenter + p.xy * uRadius;
  gl_Position = vec4(css / uView * 2.0 - 1.0, 0.0, 1.0);
  float back = clamp(0.5 - 0.5 * p.z, 0.0, 1.0);
  float dim = 1.0 - uDepth * 0.65 * back;
  gl_PointSize = max(aSeed.x * uPointScale * (1.0 - uDepth * 0.4 * back) * mix(0.75, 1.0, spread) * uDpr, 1.0);
  float tw = 0.5 + 0.5 * sin(uDustTime * (1.5 + aSeed.z) + aSeed.y * 60.0);
  float sparkle = 1.0 - uTwinkle * 0.75 * tw * tw;
  float reveal = smoothstep(0.0, 0.3, (-1.15 + 2.4 * uIntro) - p.y);
  int tone = int(aHome.w + 0.5);
  vColor = uTones[tone];
  vAlpha = life * dim * sparkle * reveal * (tone == 4 ? 0.4 : 0.7) * (1.0 + uLevel * 0.8);
}
`;

  const DUST_FS = `#version 300 es
precision highp float;
in vec3 vColor;
in float vAlpha;
uniform float uRound;
out vec4 fragColor;
void main() {
  float a = vAlpha;
  if (uRound > 0.5) a *= smoothstep(1.0, 0.35, length(gl_PointCoord - 0.5) * 2.0);
  fragColor = vec4(vColor * a, a * 0.6);
}
`;

  /* ---------------------------------------------------------------- GL helpers */
  function compile(gl, type, src) {
    const s = gl.createShader(type);
    gl.shaderSource(s, src);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s));
    return s;
  }
  function program(gl, vs, fs) {
    const p = gl.createProgram();
    gl.attachShader(p, compile(gl, gl.VERTEX_SHADER, vs));
    gl.attachShader(p, compile(gl, gl.FRAGMENT_SHADER, fs));
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p));
    const loc = {};
    const n = gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS);
    for (let i = 0; i < n; i++) {
      const name = gl.getActiveUniform(p, i).name.replace(/\[0\]$/, "");
      loc[name] = gl.getUniformLocation(p, name);
    }
    return { p, loc };
  }

  /* ---------------------------------------------------------------- the ball */
  class CrystalBall {
    constructor(canvas, options) {
      const o = Object.assign({}, PRESETS[options.preset || "plasma"], options);
      this.o = o;
      this.canvas = canvas;
      const gl = canvas.getContext("webgl2", { alpha: true, premultipliedAlpha: true, antialias: false, powerPreference: "low-power" });
      if (!gl) throw new Error("WebGL2 unavailable");
      this.gl = gl;
      this.field = program(gl, FIELD_VS, FIELD_FS);
      this.dust = program(gl, DUST_VS, DUST_FS);

      this.triVao = gl.createVertexArray();
      gl.bindVertexArray(this.triVao);
      const tri = gl.createBuffer();
      gl.bindBuffer(gl.ARRAY_BUFFER, tri);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
      const pos = gl.getAttribLocation(this.field.p, "position");
      gl.enableVertexAttribArray(pos);
      gl.vertexAttribPointer(pos, 2, gl.FLOAT, false, 0, 0);

      const dust = buildDust(Math.min(o.particleCount, 40000));
      this.dustCount = dust.count;
      this.dustVao = gl.createVertexArray();
      gl.bindVertexArray(this.dustVao);
      for (const [name, data] of [["aHome", dust.home], ["aSeed", dust.seed]]) {
        const b = gl.createBuffer();
        gl.bindBuffer(gl.ARRAY_BUFFER, b);
        gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
        const l = gl.getAttribLocation(this.dust.p, name);
        gl.enableVertexAttribArray(l);
        gl.vertexAttribPointer(l, 4, gl.FLOAT, false, 0, 0);
      }
      gl.bindVertexArray(null);

      this.strands = buildStrands();
      this.pal = buildPalette(parseColor(o.color));
      this.tones = new Float32Array(this.pal.tones.flat());
      this.arcs = new Float32Array(MAX_ARCS * 4);
      this.arcBirth = new Array(MAX_ARCS).fill(-10);
      this.arcLife = new Array(MAX_ARCS).fill(0.3);

      this.time = 0; this.dustTime = 0; this.frame = 0; this.last = 0;
      this.introStart = performance.now();
      this.level = 0; this.levelSmooth = 0;
      // live values, eased toward their targets every frame
      this.live = { crackle: o.crackle, flares: o.flares, glow: o.glow, sparks: o.sparks, speed: 1, dustSpeed: o.dustSpeed, heat: 0, dim: 1 };
      this.running = false;
      this.resize();
      this._ro = new ResizeObserver(() => this.resize());
      this._ro.observe(canvas);
    }

    resize() {
      const rect = this.canvas.getBoundingClientRect();
      const w = Math.max(1, rect.width), h = Math.max(1, rect.height);
      let dpr = Math.min(window.devicePixelRatio || 1, 2);
      if (w * h * dpr * dpr > PIXEL_BUDGET) dpr = Math.sqrt(PIXEL_BUDGET / (w * h));
      this.w = w; this.h = h; this.dpr = dpr;
      this.canvas.width = Math.round(w * dpr);
      this.canvas.height = Math.round(h * dpr);
    }

    intro() { this.introStart = performance.now(); }
    setLevel(v) { this.level = clamp(v || 0, 0, 1); }

    targets(state) {
      const o = this.o, L = this.levelSmooth;
      const t = { crackle: o.crackle, flares: o.flares, glow: o.glow, sparks: o.sparks, speed: 1, dustSpeed: o.dustSpeed, heat: 0, dim: 1 };
      if (state === "thinking") { t.crackle += 0.25; t.flares += 0.2; t.sparks *= 2; t.speed = 1.9; t.dustSpeed *= 1.6; }
      if (state === "listening") { t.glow *= 1.1; t.crackle += L * 0.6; t.flares += 0.1 + L * 0.5; t.sparks *= 1 + L * 2; t.heat = L; }
      if (state === "speaking") { t.glow *= 1 + L * 0.5; t.crackle += L * 0.5; t.flares += L * 0.6; t.sparks *= 1 + L * 3; t.speed = 1.2 + L * 0.8; t.dustSpeed *= 1 + L; t.heat = L * 1.2; }
      if (state === "locked") { t.glow *= 0.55; t.speed = 0.45; t.dustSpeed *= 0.5; t.dim = 0.6; t.sparks *= 0.3; }
      return t;
    }

    render(now, state) {
      const gl = this.gl, o = this.o;
      const dt = this.last ? Math.min((now - this.last) / 1000, 0.1) : 0.016;
      this.last = now;
      this.levelSmooth = lerp(this.levelSmooth, this.level, this.level > this.levelSmooth ? 0.5 : 0.15);
      const tg = this.targets(state);
      tg.flares = Math.min(tg.flares, 1.3);
      const ease = 1 - Math.exp(-dt * 6);
      for (const k in this.live) this.live[k] = lerp(this.live[k], tg[k], ease);
      const lv = this.live;

      this.time += dt * lv.speed;
      this.dustTime += dt * lv.dustSpeed;
      this.frame++;

      const intro = clamp((now - this.introStart) / 1000 / INTRO_SECONDS, 0, 1);
      const presence = easeOut(smooth(0, 0.55, intro)) * lv.dim;
      const unfold = easeOut(smooth(0.1, 0.8, intro));
      const bloom = easeOut(smooth(0.3, 1, intro)) * lv.dim;
      const inside = easeOut(smooth(0.35, 1, intro)) * lv.dim;
      const dustIntro = smooth(0.25, 1, intro);

      // spawn arcs
      for (let i = 0; i < MAX_ARCS; i++) {
        const age = (this.time - this.arcBirth[i]) / this.arcLife[i];
        if (age >= 1 && intro > 0.6 && Math.random() < lv.sparks * dt * 1.4) {
          this.arcBirth[i] = this.time;
          this.arcLife[i] = 0.18 + Math.random() * 0.25;
          this.arcs.set([Math.random() * Math.PI * 2 - Math.PI, 0.12 + Math.random() * 0.3, 0, Math.random()], i * 4);
        }
        this.arcs[i * 4 + 2] = clamp((this.time - this.arcBirth[i]) / this.arcLife[i], 0, 1);
      }

      const R = (Math.min(this.w, this.h) * o.size) / 2;
      const cx = this.w / 2, cy = this.h / 2;

      gl.viewport(0, 0, this.canvas.width, this.canvas.height);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.enable(gl.BLEND);
      gl.blendFunc(gl.ONE, gl.ONE);

      // field (rim, glow, haze, arcs)
      const F = this.field.loc, P = this.pal, S = this.strands;
      gl.useProgram(this.field.p);
      gl.uniform2f(F.uCenter, cx, cy);
      gl.uniform2f(F.uView, this.w, this.h);
      gl.uniform1f(F.uRadius, R);
      gl.uniform1f(F.uDpr, this.dpr);
      gl.uniform1f(F.uLine, Math.max(0.9, R * 0.0075));
      gl.uniform1f(F.uTime, this.time);
      gl.uniform1f(F.uFrame, this.frame);
      gl.uniform1f(F.uBins, Math.max(64, Math.round((Math.PI * 2 * R) / 3)));
      gl.uniform1f(F.uStrands, o.strands);
      gl.uniform1f(F.uCrackle, lv.crackle);
      gl.uniform1f(F.uFlares, lv.flares);
      gl.uniform1f(F.uGlow, lv.glow);
      gl.uniform1f(F.uHaze, o.haze);
      gl.uniform1f(F.uFill, o.fill);
      gl.uniform1f(F.uPresence, presence);
      gl.uniform1f(F.uUnfold, unfold);
      gl.uniform1f(F.uBloom, bloom);
      gl.uniform1f(F.uInside, inside);
      gl.uniform3fv(F.uRim, P.rim); gl.uniform3fv(F.uRimHot, P.rimHot); gl.uniform3fv(F.uRimMid, P.rimMid);
      gl.uniform3fv(F.uRimDeep, P.rimDeep); gl.uniform3fv(F.uSpark, P.spark); gl.uniform3fv(F.uSparkGlow, P.sparkGlow);
      gl.uniform3fv(F.uHazeColor, P.haze); gl.uniform3fv(F.uEdgeColor, P.edge);
      // "heat" travels round the rim while Ultron speaks or hears you
      gl.uniform4f(F.uHeat, this.time * 0.9, 1, lv.heat, 0);
      gl.uniform4fv(F.uHarmonics, S.harmonics); gl.uniform4fv(F.uRates, S.rates); gl.uniform4fv(F.uPhases, S.phases);
      gl.uniform4fv(F.uFlareHarmonics, S.flareHarmonics); gl.uniform4fv(F.uFlareRates, S.flareRates); gl.uniform4fv(F.uFlarePhases, S.flarePhases);
      gl.uniform4fv(F.uArcs, this.arcs);
      gl.bindVertexArray(this.triVao);
      gl.drawArrays(gl.TRIANGLES, 0, 3);

      // dust
      const D = this.dust.loc;
      gl.useProgram(this.dust.p);
      gl.uniform2f(D.uView, this.w, this.h);
      gl.uniform2f(D.uCenter, cx, cy);
      gl.uniform1f(D.uRadius, R);
      gl.uniform1f(D.uDpr, this.dpr);
      gl.uniform1f(D.uDepth, o.depth);
      gl.uniform1f(D.uTwinkle, o.twinkle);
      gl.uniform1f(D.uIntro, dustIntro);
      gl.uniform1f(D.uPointScale, clamp(R / 150, 0.6, 1.6));
      gl.uniform1f(D.uLevel, this.levelSmooth * lv.dim);
      gl.uniform1f(D.uDustTime, this.dustTime);
      gl.uniform2f(D.uTurn, o.sway * 0.6 * Math.sin(this.dustTime * 0.21), o.sway * 0.18 * Math.sin(this.dustTime * 0.13 + 1));
      gl.uniform1f(D.uMotion, MOTIONS[o.motion] || 0);
      gl.uniform1f(D.uFill, o.fill);
      gl.uniform3fv(D.uTones, this.tones);
      gl.uniform1f(D.uRound, o.particleShape === "round" ? 1 : 0);
      gl.bindVertexArray(this.dustVao);
      gl.drawArrays(gl.POINTS, 0, this.dustCount);
      gl.bindVertexArray(null);
    }
  }

  /* ---------------------------------------------------------------- wiring */
  function bodyState() {
    const c = document.body.classList;
    if (c.contains("locked")) return "locked";
    if (c.contains("speaking")) return "speaking";
    if (c.contains("listening")) return "listening";
    if (c.contains("thinking") || c.contains("understanding")) return "thinking";
    return "idle";
  }

  function start() {
    const canvas = document.getElementById("orbCanvas");
    if (!canvas) return;
    let ball;
    try {
      ball = new CrystalBall(canvas, ULTRON);
    } catch (e) {
      console.warn("Crystal orb disabled:", e.message);   // the CSS orb stays
      return;
    }
    document.getElementById("orb").classList.add("crystal");

    let wasHidden = true, lastDraw = 0;
    // 24 frames a second: smooth to the eye, and less than half the work of 60 for the laptop's graphics chip
    const FRAME_MS = 1000 / (window.ULTRON_FPS || 24);
    const loop = (now) => {
      const hidden = document.hidden || document.body.classList.contains("mode-bar") || canvas.offsetParent === null;
      if (hidden) { wasHidden = true; ball.last = 0; setTimeout(() => requestAnimationFrame(loop), 250); return; }
      if (wasHidden) { wasHidden = false; ball.resize(); ball.intro(); }
      // while the brain writes its answer it needs every core: the orb slows to 12 frames a second
      const thinking = document.body.classList.contains("thinking");
      if (now - lastDraw < (thinking ? 2 * FRAME_MS : FRAME_MS) - 2) { requestAnimationFrame(loop); return; }
      lastDraw = now;
      window.__orbFrames = (window.__orbFrames || 0) + 1;
      const state = bodyState();
      // the voice / microphone loudness comes from app.js
      let lvl = typeof window.ultronLevel === "function" ? window.ultronLevel() : null;
      if (state === "speaking" && lvl == null) lvl = 0.35 + 0.25 * Math.sin(now / 90) * Math.sin(now / 37);   // browser voice: no level
      ball.setLevel(lvl);
      ball.render(now, state);
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
    window.UltronOrb = ball;
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start);
  else start();
})();

#version 300 es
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

uint scramble(uint v) {
  v = v * 747796405u + 2891336453u;
  uint w = ((v >> ((v >> 28u) + 4u)) ^ v) * 277803737u;
  return (w >> 22u) ^ w;
}
float random(uint v) { return float(scramble(v)) * (1.0 / 4294967295.0); }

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

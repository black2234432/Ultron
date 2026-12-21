#version 300 es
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

uint scramble(uint v) {
  v = v * 747796405u + 2891336453u;
  uint w = ((v >> ((v >> 28u) + 4u)) ^ v) * 277803737u;
  return (w >> 22u) ^ w;
}
float random(uint v) { return float(scramble(v)) * (1.0 / 4294967295.0); }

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

#version 300 es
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

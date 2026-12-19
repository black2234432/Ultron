/* Ultron's HUD around the orb: tick ring, counter-rotating arcs, a radar sweep while listening or thinking,
 * and voice bars that follow the sound. Drawn on a 2D canvas at 24 frames a second (cheap for the laptop's
 * graphics chip), paused in the top bar, while the window is hidden, and with "reduce motion". */
(() => {
  "use strict";
  const FPS = window.ULTRON_FPS || 24;
  const TAU = Math.PI * 2;
  const RED = [255, 40, 40];
  const rgba = (a, c = RED) => `rgba(${c[0]},${c[1]},${c[2]},${a})`;

  function state() {
    const c = document.body.classList;
    if (c.contains("locked")) return "locked";
    if (c.contains("speaking")) return "speaking";
    if (c.contains("listening")) return "listening";
    if (c.contains("thinking") || c.contains("understanding") || c.contains("searching")) return "thinking";
    return "idle";
  }

  function start() {
    const canvas = document.getElementById("hudCanvas");
    if (!canvas || !canvas.getContext) return;
    const ctx = canvas.getContext("2d");
    const still = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)");
    let w = 0, h = 0, dpr = 1, last = 0, t = 0, opened = 0, wasHidden = true;
    let sweep = 0, spinA = 0, spinB = 0, level = 0, energy = 0;
    const bars = new Float32Array(72);

    function resize() {
      const r = canvas.getBoundingClientRect();
      dpr = Math.min(window.devicePixelRatio || 1, 1.5);
      w = Math.max(1, r.width); h = Math.max(1, r.height);
      canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr);
    }
    new ResizeObserver(resize).observe(canvas);

    function arc(r, a0, a1, width, color) {
      ctx.beginPath(); ctx.arc(0, 0, r, a0, a1); ctx.lineWidth = width; ctx.strokeStyle = color; ctx.stroke();
    }

    function draw(now) {
      const dt = last ? Math.min((now - last) / 1000, 0.2) : 1 / FPS;
      last = now; t += dt;
      const st = state();
      // how lively: idle 0, thinking 0.6, listening / speaking 1
      const target = st === "speaking" || st === "listening" ? 1 : st === "thinking" ? 0.6 : st === "locked" ? 0.15 : 0;
      energy += (target - energy) * Math.min(1, dt * 4);
      const lv = typeof window.ultronLevel === "function" ? window.ultronLevel() : null;
      const want = lv == null ? (st === "speaking" ? 0.35 + 0.25 * Math.sin(now / 90) : 0) : lv;
      level += (want - level) * Math.min(1, dt * (want > level ? 14 : 5));
      spinA += dt * (0.08 + 0.5 * energy);
      spinB -= dt * (0.05 + 0.35 * energy);
      sweep += dt * (st === "thinking" ? 3.2 : 2.0);
      // the ring draws itself in when the dashboard opens
      const grow = Math.min(1, (now - opened) / 900);
      const ease = 1 - Math.pow(1 - grow, 3);

      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      ctx.clearRect(0, 0, w, h);
      ctx.translate(w / 2, h / 2);
      const R = Math.min(w, h) / 2;
      const alpha = st === "locked" ? 0.35 : 0.55 + 0.35 * energy;

      // 1. tick ring (every 5th tick longer), turning slowly
      ctx.save(); ctx.rotate(spinA * 0.4);
      const ticks = 120, shown = Math.floor(ticks * ease);
      for (let i = 0; i < shown; i++) {
        const a = (i / ticks) * TAU, long = i % 10 === 0, mid = i % 5 === 0;
        const r0 = R * 0.93, r1 = R * (long ? 0.86 : mid ? 0.89 : 0.91);
        ctx.beginPath();
        ctx.moveTo(Math.cos(a) * r0, Math.sin(a) * r0); ctx.lineTo(Math.cos(a) * r1, Math.sin(a) * r1);
        ctx.lineWidth = long ? 1.6 : 1; ctx.strokeStyle = rgba((long ? 0.8 : 0.35) * alpha);
        ctx.stroke();
      }
      ctx.restore();

      // 2. two broken arcs turning against each other
      ctx.save(); ctx.rotate(spinA);
      for (let k = 0; k < 3; k++) {
        const a0 = (k / 3) * TAU;
        arc(R * 0.82, a0, a0 + TAU * 0.22 * ease, 2, rgba(0.75 * alpha));
      }
      ctx.restore();
      ctx.save(); ctx.rotate(spinB);
      for (let k = 0; k < 4; k++) {
        const a0 = (k / 4) * TAU + 0.3;
        arc(R * 0.76, a0, a0 + TAU * 0.09 * ease, 4, rgba(0.45 * alpha, [210, 0, 0]));
      }
      ctx.restore();

      // 3. radar sweep while listening or thinking
      if (energy > 0.05 && st !== "speaking") {
        const span = 0.9, a = sweep % TAU;
        const g = ctx.createConicGradient ? ctx.createConicGradient(a - span, 0, 0) : null;
        if (g) {
          g.addColorStop(0, rgba(0)); g.addColorStop(span / TAU, rgba(0.28 * energy)); g.addColorStop(span / TAU + 0.001, rgba(0));
          ctx.beginPath(); ctx.moveTo(0, 0); ctx.arc(0, 0, R * 0.9, a - span, a); ctx.closePath();
          ctx.fillStyle = g; ctx.fill();
        }
        arc(R * 0.9, a - 0.02, a, 2.5, rgba(0.9 * energy));
      }

      // 4. voice bars around the ring, following the sound
      const n = bars.length, loud = Math.max(level, 0.04 * energy);
      for (let i = 0; i < n; i++) {
        const wobble = 0.55 + 0.45 * Math.sin(t * 7 + i * 1.7) * Math.sin(t * 3.1 + i * 0.6);
        const v = loud * wobble;
        bars[i] += (v - bars[i]) * Math.min(1, dt * 12);
      }
      if (loud > 0.01) {
        ctx.save(); ctx.rotate(-Math.PI / 2);
        for (let i = 0; i < n; i++) {
          const a = (i / n) * TAU, len = R * 0.14 * bars[i];
          if (len < 0.5) continue;
          const r0 = R * 0.95;
          ctx.beginPath();
          ctx.moveTo(Math.cos(a) * r0, Math.sin(a) * r0);
          ctx.lineTo(Math.cos(a) * (r0 + len), Math.sin(a) * (r0 + len));
          ctx.lineWidth = 2; ctx.lineCap = "round"; ctx.strokeStyle = rgba(0.35 + 0.6 * bars[i]);
          ctx.stroke();
        }
        ctx.restore();
      }

      // 5. four corner brackets, like a target lock
      ctx.save(); ctx.rotate(Math.PI / 4 + spinB * 0.2);
      for (let k = 0; k < 4; k++) {
        ctx.rotate(TAU / 4);
        arc(R * 0.99, -0.06 * ease, 0.06 * ease, 1.5, rgba(0.6 * alpha));
      }
      ctx.restore();
    }

    const frame = 1000 / FPS;
    let lastDraw = 0;
    const loop = (now) => {
      const hidden = document.hidden || document.body.classList.contains("mode-bar") || canvas.offsetParent === null;
      if (hidden || (still && still.matches)) {
        // "reduce motion": the ring stays, still
        if (!hidden && wasHidden) { resize(); opened = -1e9; last = 0; draw(now); }
        wasHidden = hidden;
        last = 0;
        setTimeout(() => requestAnimationFrame(loop), 250);
        return;
      }
      if (wasHidden) { wasHidden = false; resize(); opened = now; }
      if (now - lastDraw >= frame - 2) { lastDraw = now; draw(now); window.__hudFrames = (window.__hudFrames || 0) + 1; }
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start);
  else start();
})();

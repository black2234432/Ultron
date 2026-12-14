/* ULTRON dashboard logic.
 * Talks to Python through window.pywebview.api (see app/api.py).
 * Opened in a normal browser, it runs a demo mode with fake data (for design previews).
 */
"use strict";

const $ = (s) => document.querySelector(s);
const esc = (s) => String(s ?? "").replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
const pad = (n) => String(n).padStart(2, "0");
const hhmm = (ts) => { const d = new Date(ts * 1000); return `${pad(d.getHours())}:${pad(d.getMinutes())}`; };
const mmss = (s) => { s = Math.max(0, Math.ceil(s)); const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), x = s % 60; return h ? `${h}:${pad(m)}:${pad(x)}` : `${pad(m)}:${pad(x)}`; };

let api = null;
let state = null;
let lastMsgId = 0;
let mode = "bar";
let busy = false;
let lang = "en";
const shown = new Set();

/* ------------------------------------------------------------------ boot */
function boot(realApi, demo = false) {
  if (api) return;
  api = realApi;
  const params = new URLSearchParams(location.search);
  if (demo) setMode(params.get("mode") === "bar" ? "bar" : "full");
  buildWaves();
  buildKeypad();
  bindUI();
  tick();
  setInterval(tick, 1000);
  setInterval(animateWaves, 120);
}
window.addEventListener("pywebviewready", () => boot(window.pywebview.api));
setTimeout(() => { if (!api) boot(new DemoApi(), true); }, 700);

/* ------------------------------------------------------------------ mode */
function setMode(m) {
  mode = m;
  document.body.classList.toggle("mode-bar", m === "bar");
  document.body.classList.toggle("mode-full", m === "full");
}

async function expand() {
  if (mode === "full") return;
  await api.expand();
  setMode("full");
  const g = await api.greeting();
  const st = $("#orbState");
  st.textContent = g.text; st.classList.add("greet");
  speak(g.text, g.lang);
  setTimeout(() => { st.classList.remove("greet"); setOrbLabel(); }, 3500);
  if (!(state && state.locked) && state && state.has_pin) setTimeout(() => $("#chatInput").focus(), 300);
  scrollChat();
}
async function collapse() {
  await api.collapse();
  setMode("bar");
}
window.ultron = { hotkey: async () => { await expand(); $("#chatInput").focus(); }, listen: () => listen() };

/* ------------------------------------------------------------------ polling */
async function tick() {
  try {
    state = await api.get_state(lastMsgId);
  } catch (e) { console.error(e); return; }
  if (state.mode && state.mode !== mode) setMode(state.mode);
  renderClock();
  renderLock();
  renderTimers();
  renderObjectives();
  renderReminders();
  renderWeather();
  renderLists();
  renderMessages(state.messages || []);
  renderFooter();
  for (const ev of state.events || []) onEvent(ev);
}

function onEvent(ev) {
  chime();
  toast(ev.text);
  speak(ev.text, ev.lang);
  const bar = $("#bar");
  bar.classList.remove("alert"); void bar.offsetWidth; bar.classList.add("alert");
}

/* ------------------------------------------------------------------ renderers */
const DAYS_EN = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

function renderClock() {
  const d = new Date(state.now * 1000);
  $("#barTime").textContent = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  $("#clock").textContent = `${DAYS_EN[d.getDay()]} ${d.getDate()} ${MONTHS[d.getMonth()]} ${d.getFullYear()} · ${pad(d.getHours())}:${pad(d.getMinutes())}`;
  // week strip
  const week = $("#week");
  const key = d.toDateString();
  if (week.dataset.key !== key + (state.reminders || []).length) {
    week.dataset.key = key + (state.reminders || []).length;
    const days = new Set((state.reminders || []).map((r) => new Date(r.due * 1000).toDateString()));
    let html = "";
    for (let i = 0; i < 7; i++) {
      const x = new Date(d); x.setDate(d.getDate() + i);
      html += `<div class="day ${i === 0 ? "today" : ""} ${days.has(x.toDateString()) ? "has" : ""}">${DAYS_EN[x.getDay()]}<b>${x.getDate()}</b></div>`;
    }
    week.innerHTML = html;
  }
}

function renderTimers() {
  const ts = state.timers || [];
  const big = $("#timerBig"), bar = $("#timerBar"), info = $("#timerInfo");
  if (!ts.length) {
    big.textContent = "00:00"; big.classList.add("idle"); bar.style.width = "0%";
    info.innerHTML = `<span>No timer running</span><span></span>`;
    $("#barTimer").textContent = "";
  } else {
    const t = ts[0];
    big.textContent = mmss(t.remaining); big.classList.remove("idle");
    bar.style.width = `${100 * (1 - t.remaining / t.total)}%`;
    info.innerHTML = `<span>${esc(t.label)}</span><span>ends ${hhmm(state.now + t.remaining)} <button class="x" style="opacity:1" data-cancel="${t.id}">✕</button></span>`;
    $("#barTimer").textContent = mmss(t.remaining);
  }
  $("#timerList").innerHTML = ts.slice(1).map((t) =>
    `<div class="row"><span>${esc(t.label)}</span><span><b>${mmss(t.remaining)}</b> <button class="x" data-cancel="${t.id}">✕</button></span></div>`).join("");
}

function renderObjectives() {
  const os = state.objectives || [];
  const sig = JSON.stringify(os);
  const box = $("#objectives");
  if (box.dataset.sig === sig) return;
  box.dataset.sig = sig;
  box.innerHTML = os.length ? os.map((o) =>
    `<div class="row obj ${o.done ? "done" : ""}" data-obj="${o.id}"><span class="check"></span><span class="txt">${esc(o.text)}</span><button class="x" data-del-obj="${o.id}">✕</button></div>`).join("")
    : `<div class="empty">No objectives yet. Type one below, or say “Ultron, add objective…”.</div>`;
  const done = os.filter((o) => o.done).length;
  $("#objBar").style.width = os.length ? `${(100 * done) / os.length}%` : "0%";
  $("#objCount").textContent = os.length ? `${done} / ${os.length}` : "";
}

function dayLabel(ts) {
  const d = new Date(ts * 1000), now = new Date(state.now * 1000);
  const diff = Math.round((new Date(d.toDateString()) - new Date(now.toDateString())) / 864e5);
  if (diff === 0) return `Today ${hhmm(ts)}`;
  if (diff === 1) return `Tomorrow ${hhmm(ts)}`;
  if (diff < 7) return `${DAYS_EN[d.getDay()]} ${hhmm(ts)}`;
  return `${d.getDate()} ${MONTHS[d.getMonth()]}`;
}

function renderReminders() {
  const rs = state.reminders || [];
  const sig = JSON.stringify(rs) + new Date(state.now * 1000).getDate();
  if ($("#reminders").dataset.sig === sig) return;
  $("#reminders").dataset.sig = sig;
  $("#reminders").innerHTML = rs.length ? rs.map((r) =>
    `<div class="row"><span>${dayLabel(r.due)}</span><span><b>${esc(r.text)}</b> <button class="x" data-del-rem="${r.id}">✕</button></span></div>`).join("")
    : `<div class="empty">No reminders. Try “remind me at 18:30 to call mom”.</div>`;
  $("#agenda").innerHTML = rs.length ? rs.slice(0, 5).map((r) =>
    `<div class="row"><span>${dayLabel(r.due)}</span><b>${esc(r.text)}</b></div>`).join("")
    : `<div class="empty">Nothing planned. Google Calendar sync arrives in step 9.</div>`;
}

function renderWeather() {
  const w = state.weather || {};
  const box = $("#weather");
  const sig = JSON.stringify(w.cities) + w.error;
  if (box.dataset.sig === sig) return;
  box.dataset.sig = sig;
  if (!w.cities || !w.cities.length) {
    box.innerHTML = `<div class="empty">${w.error ? "Weather unavailable (offline?). Retrying…" : "Loading weather…"}</div>`;
    return;
  }
  box.innerHTML = w.cities.map((c) => `
    <div class="city"><div><div class="n">${esc(c.name.toUpperCase())}</div><div class="t">${c.temp}°</div></div>
    <div class="d">${esc(c.desc_en)}<br>Wind ${c.wind} km/h · ${c.humidity}%<br>Tomorrow ${c.tomorrow_min}° / ${c.tomorrow_max}°</div></div>`).join("");
}

function renderLists() {
  const s = state.searches || [], a = state.activity || [];
  const sig = JSON.stringify([s, a]);
  if ($("#searches").dataset.sig === sig) return;
  $("#searches").dataset.sig = sig;
  $("#searches").innerHTML = s.length ? s.map((x) => `<div class="row"><b>${esc(x.text)}</b><span>${hhmm(x.ts)}</span></div>`).join("")
    : `<div class="empty">Say “search …” or type below.</div>`;
  $("#activity").innerHTML = a.length ? a.map((x) => `<div class="row"><span>${esc(x.text)}</span><span>${hhmm(x.ts)}</span></div>`).join("")
    : `<div class="empty">Opened apps, phone messages and security events appear here.</div>`;
}

function renderMessages(msgs) {
  const box = $("#messages");
  let added = false;
  for (const m of msgs) {
    lastMsgId = Math.max(lastMsgId, m.id);
    if (shown.has(m.id)) continue;
    shown.add(m.id);
    const who = m.role === "user" ? `You · ${m.source === "voice" ? "🎙 voice" : "⌨ typed"}` : "Ultron";
    const el = document.createElement("div");
    el.className = `msg ${m.role === "user" ? "user" : "ultron"}`;
    el.innerHTML = `<small>${who} · ${hhmm(m.ts)}</small>${esc(m.text)}${m.action ? `<div class="act">action: ${esc(m.action)}</div>` : ""}`;
    const typing = box.querySelector(".typing");
    box.insertBefore(el, typing || null);
    added = true;
  }
  while (box.children.length > 120) box.removeChild(box.firstChild);
  if (added) scrollChat();
}
const scrollChat = () => { const b = $("#messages"); b.scrollTop = b.scrollHeight; };

function renderFooter() {
  const s = state.system || {};
  $("#ftSys").textContent = s.cpu != null ? `CPU ${Math.round(s.cpu)}% · RAM ${s.ram_used}/${s.ram_total} GB` : "CPU — · RAM —";
  const b = state.brain || {};
  const label = { ready: b.model, loading: "brain loading…", not_installed: "brain not installed · run setup", error: "brain error", idle: "brain idle" }[b.status] || b.status;
  $("#ftBrain").innerHTML = `<i class="dot ${b.status === "ready" ? "" : "dim"}"></i>${esc(label)} · ${state.memory_count || 0} memories`;
  const v = state.voice || {};
  const vl = { ready: "Deep voice · FR + EN", loading: "Voice loading…", not_installed: "Deep voice not installed · run setup", error: "Voice error", off: "Voice off", idle: "Voice idle" }[v.status] || "Voice —";
  $("#ftVoice").innerHTML = `<i class="dot ${v.status === "ready" ? "" : "dim"}"></i>${esc(vl)}`;
  $("#ftVoice").title = v.error || "";
  const ears = state.listen || {};
  const el = { ready: `Ears · Whisper ${ears.model || ""} · FR + EN`, loading: "Ears loading…", not_installed: "Voice input not installed", error: "Microphone / ears error", off: "Voice input off", idle: "Ears idle" }[ears.status] || "Ears —";
  $("#ftEars").innerHTML = `<i class="dot ${ears.status === "ready" ? "" : "dim"}"></i>${esc(el)}`;
  $("#ftEars").title = ears.error || "";
}

/* ------------------------------------------------------------------ lock */
let pin = "", pinStage = "unlock", firstPin = "";
function renderLock() {
  const needSetup = !state.has_pin;
  const locked = needSetup || state.locked;
  document.body.classList.toggle("locked", locked);
  if (!locked) { pinStage = "unlock"; return; }
  if (needSetup && pinStage === "unlock") { pinStage = "create"; pin = ""; }
  const T = $("#lockTitle"), S = $("#lockSub"), H = $("#lockHint");
  if (pinStage === "create") {
    T.textContent = "WELCOME, SIR"; S.textContent = "FIRST START · PREMIER DÉMARRAGE"; H.textContent = "CREATE YOUR PIN (4–8 DIGITS) · CRÉEZ VOTRE CODE";
  } else if (pinStage === "confirm") {
    T.textContent = "CONFIRM PIN"; S.textContent = "ONE MORE TIME · ENCORE UNE FOIS"; H.textContent = "RETYPE YOUR PIN · RETAPEZ LE CODE";
  } else {
    T.textContent = "ULTRON · LOCKED"; S.textContent = "VOICE NOT RECOGNISED · VOIX NON RECONNUE"; H.textContent = "ENTER PIN TO UNLOCK · ENTREZ LE CODE PIN";
    if (state.pin_blocked_for > 0) $("#pinErr").textContent = `TOO MANY TRIES · WAIT ${state.pin_blocked_for}s`;
  }
  drawPin();
  if (mode === "full" && document.activeElement !== $("#pinInput")) $("#pinInput").focus();
}
function drawPin() {
  const slots = Math.max(4, Math.min(8, pin.length + 1));
  let html = "";
  for (let i = 0; i < slots; i++) html += `<span class="${i < pin.length ? "on" : ""} ${i === pin.length ? "cur" : ""}"></span>`;
  $("#pinDots").innerHTML = html;
}
function pinKey(k) {
  if (k === "del") pin = pin.slice(0, -1);
  else if (k === "ok") return submitPin();
  else if (/^\d$/.test(k) && pin.length < 8) pin += k;
  $("#pinErr").textContent = "";
  drawPin();
}
function pinFail(msg) {
  $("#pinErr").textContent = msg; pin = ""; drawPin();
  const d = $("#pinDots"); d.classList.remove("shake"); void d.offsetWidth; d.classList.add("shake");
}
async function submitPin() {
  if (pin.length < 4) return pinFail("PIN TOO SHORT · CODE TROP COURT");
  if (pinStage === "create") { firstPin = pin; pin = ""; pinStage = "confirm"; renderLock(); return; }
  if (pinStage === "confirm") {
    if (pin !== firstPin) { pinStage = "create"; firstPin = ""; renderLock(); return pinFail("PINS DIFFERENT · CODES DIFFÉRENTS"); }
    const r = await api.set_pin(pin); pin = ""; firstPin = "";
    if (!r.ok) { pinStage = "create"; return pinFail(String(r.error).toUpperCase()); }
    pinStage = "unlock"; await tick(); speak("Your PIN is set, sir. Welcome.", "en"); return;
  }
  const r = await api.unlock(pin);
  if (r.ok) { pin = ""; await tick(); speak("Welcome back, sir.", "en"); $("#chatInput").focus(); return; }
  if (r.error === "blocked") return pinFail(`TOO MANY TRIES · WAIT ${r.wait}s`);
  pinFail(`WRONG PIN · ${r.left} ${r.left === 1 ? "TRY" : "TRIES"} LEFT`);
}
function buildKeypad() {
  const keys = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "del", "0", "ok"];
  $("#keypad").innerHTML = keys.map((k) => `<button data-key="${k}" class="${k === "ok" ? "ok" : ""}">${k === "del" ? "⌫" : k === "ok" ? "OK" : k}</button>`).join("");
}

/* ------------------------------------------------------------------ chat */
async function send(text, source = "typed") {
  text = text.trim();
  if (!text || busy) return;
  busy = true;
  document.body.classList.add("thinking");
  setOrbLabel("THINKING");
  // optimistic bubble while Python works
  const box = $("#messages");
  const tmp = document.createElement("div");
  tmp.className = "msg user"; tmp.innerHTML = `<small>You · ${source === "voice" ? "🎙 voice" : "⌨ typed"} · now</small>${esc(text)}`;
  const typing = document.createElement("div");
  typing.className = "msg ultron typing"; typing.innerHTML = "<span></span><span></span><span></span>";
  box.append(tmp, typing); scrollChat();
  try {
    const r = await api.send_message(text, source);
    tmp.remove(); typing.remove();
    await tick();
    if (r && r.ok) { lang = r.lang; if (!r.silent) speak(r.reply, r.lang); }
  } catch (e) {
    typing.remove(); console.error(e);
  } finally {
    busy = false;
    document.body.classList.remove("thinking");
    setOrbLabel();
  }
}

/* ------------------------------------------------------------------ ears (step 4: you talk) */
let listening = false, lastListenCall = 0;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
function setBarStatus(t) { $("#barStatus").textContent = t || ""; }

async function listen() {
  const now = Date.now();
  if (now - lastListenCall < 400) return;           // the same key press can arrive twice
  lastListenCall = now;
  if (listening) { await api.stop_listening(); return; } // second press = "I'm done talking"
  if (busy) return;
  const ears = (state && state.listen) || {};
  if (state && state.locked) return;
  if (ears.status !== "ready") {
    const why = { loading: "My ears are still loading, sir. One moment.", not_installed: "Voice input isn't installed, sir. Run setup.bat.",
      off: "Voice input is turned off in settings, sir.", error: `My microphone failed, sir: ${ears.error || ""}` }[ears.status] || "Voice input isn't ready yet, sir.";
    toast(why); return;
  }
  await stopSpeaking();
  const r = await api.start_listening();
  if (!r.ok) { toast(r.error === "busy" ? "Still listening, sir." : `I can't listen right now, sir (${r.error}).`); return; }
  listening = true;
  document.body.classList.add("listening");
  setOrbLabel("LISTENING"); setBarStatus("Listening…");
  beep(660);
  let result = null;
  while (true) {
    let st;
    try { st = await api.listen_status(); } catch (e) { break; }
    const lvl = st.level || 0;
    voiceLevel = lvl;
    const ring = $("#micRing"); if (ring) ring.style.transform = `scale(${1 + lvl * 0.5})`;
    const core = document.querySelector(".core"); if (core) core.style.transform = `scale(${1 + lvl * 0.25})`;
    if (st.state === "transcribing" && !document.body.classList.contains("understanding")) {
      document.body.classList.remove("listening"); document.body.classList.add("understanding", "thinking");
      setOrbLabel("UNDERSTANDING"); setBarStatus("…"); beep(520);
    }
    if (st.state === "idle" && st.result && st.result.seq === r.seq) { result = st.result; break; }
    await sleep(80);
  }
  listening = false; voiceLevel = 0;
  document.body.classList.remove("listening", "understanding", "thinking");
  const core = document.querySelector(".core"); if (core) core.style.transform = "";
  setOrbLabel(); setBarStatus("");
  if (!result) return;
  if (result.reason === "ok" && result.text) {
    if (mode === "bar") setBarStatus("Thinking…");
    await send(result.text, "voice");
    setBarStatus("");
  } else if (result.reason === "no_speech") {
    toast("I didn't catch that, sir. · Je n'ai pas entendu, monsieur.");
  } else if (result.reason === "mic_error") {
    toast("I can't reach the microphone, sir. Check Windows Settings → Privacy → Microphone.");
  } else if (result.reason === "error") {
    toast(`Speech recognition failed, sir: ${result.error || ""}`);
  }
}

function beep(freq) {
  try {
    audio = audio || new AudioContext();
    const o = audio.createOscillator(), g = audio.createGain(), t0 = audio.currentTime;
    o.type = "sine"; o.frequency.value = freq; o.connect(g); g.connect(audio.destination);
    g.gain.setValueAtTime(0.0001, t0); g.gain.exponentialRampToValueAtTime(0.12, t0 + 0.01); g.gain.exponentialRampToValueAtTime(0.0001, t0 + 0.14);
    o.start(t0); o.stop(t0 + 0.15);
  } catch (e) { /* no audio */ }
}

/* ------------------------------------------------------------------ voice (temporary: Windows voices) */
let voices = [];
if ("speechSynthesis" in window) {
  const load = () => { voices = speechSynthesis.getVoices(); };
  load(); speechSynthesis.onvoiceschanged = load;
}
function pickVoice(l) {
  const want = l === "fr" ? "fr" : "en";
  const list = voices.filter((v) => v.lang.toLowerCase().startsWith(want));
  const male = list.find((v) => /paul|henri|claude|david|mark|guy|george|ryan|male/i.test(v.name));
  return male || list[0] || null;
}
async function speak(text, l = "en") {
  if (!state || state.speak === false || !text) return;
  // 1) Ultron's own deep voice (Piper, Python side)
  if (state.voice && state.voice.status === "ready") {
    if ("speechSynthesis" in window) speechSynthesis.cancel();
    const ok = await api.say(text, l);
    if (ok) { followVoice(); return; }
  }
  // 2) fallback: a Windows voice, until the deep voice is installed
  if (!("speechSynthesis" in window)) return;
  speechSynthesis.cancel();
  const u = new SpeechSynthesisUtterance(text);
  const v = pickVoice(l); if (v) u.voice = v;
  u.lang = l === "fr" ? "fr-FR" : "en-GB";
  u.pitch = 0.55; u.rate = 0.96;
  u.onstart = () => { document.body.classList.add("speaking"); setOrbLabel("SPEAKING"); };
  u.onend = u.onerror = () => { document.body.classList.remove("speaking"); setOrbLabel(); };
  speechSynthesis.speak(u);
}

/* follow the real loudness of the deep voice to animate the orb and waves */
let voiceLevel = 0, following = false;
async function followVoice() {
  if (following) return;
  following = true;
  document.body.classList.add("speaking", "voice-live"); setOrbLabel("SPEAKING");
  let quiet = 0;
  const started = Date.now();
  while (following) {
    let r;
    try { r = await api.voice_level(); } catch (e) { break; }
    voiceLevel = r.level || 0;
    const core = document.querySelector(".core");
    if (core) { core.style.transform = `scale(${1 + voiceLevel * 0.28})`; core.style.filter = `brightness(${1 + voiceLevel * 0.8})`; }
    if (!r.speaking) { if (++quiet > 4 && Date.now() - started > 600) break; } else quiet = 0;
    await new Promise((res) => setTimeout(res, 80));
  }
  following = false; voiceLevel = 0;
  const core = document.querySelector(".core"); if (core) { core.style.transform = ""; core.style.filter = ""; }
  document.body.classList.remove("speaking", "voice-live"); setOrbLabel();
}
async function stopSpeaking() {
  if ("speechSynthesis" in window) speechSynthesis.cancel();
  try { await api.stop_speaking(); } catch (e) { /* demo */ }
  following = false;
}
function setOrbLabel(txt) {
  const el = $("#orbState");
  if (el.classList.contains("greet") && !txt) return;
  el.textContent = txt || (document.body.classList.contains("speaking") ? "SPEAKING" : "STANDING BY");
}

/* ------------------------------------------------------------------ waves, sounds, toast */
function buildWaves() {
  for (const id of ["#waveL", "#waveR"]) $(id).innerHTML = "<i></i>".repeat(14);
}
function animateWaves() {
  const active = document.body.classList.contains("speaking") || document.body.classList.contains("thinking") || listening;
  document.querySelectorAll(".wave i").forEach((i, n) => {
    const amp = following || listening ? 3 + voiceLevel * 26 : 20;
    i.style.height = active ? `${4 + Math.random() * amp}px` : `${4 + Math.abs(Math.sin(Date.now() / 600 + n * 0.6)) * 5}px`;
  });
}
let audio;
function chime() {
  try {
    audio = audio || new AudioContext();
    [880, 660, 990].forEach((f, i) => {
      const o = audio.createOscillator(), g = audio.createGain();
      o.type = "sine"; o.frequency.value = f; o.connect(g); g.connect(audio.destination);
      const t0 = audio.currentTime + i * 0.18;
      g.gain.setValueAtTime(0.0001, t0); g.gain.exponentialRampToValueAtTime(0.18, t0 + 0.02); g.gain.exponentialRampToValueAtTime(0.0001, t0 + 0.4);
      o.start(t0); o.stop(t0 + 0.42);
    });
  } catch (e) { /* no audio */ }
}
let toastTimer;
function toast(text) {
  const t = $("#toast"); t.textContent = text; t.classList.add("show");
  clearTimeout(toastTimer); toastTimer = setTimeout(() => t.classList.remove("show"), 6000);
}

/* ------------------------------------------------------------------ events */
function bindUI() {
  $("#bar").addEventListener("click", expand);
  $("#orb").addEventListener("click", () => { if (document.body.classList.contains("speaking")) stopSpeaking(); });
  $("#btnMin").addEventListener("click", collapse);
  $("#btnLock").addEventListener("click", async () => {
    if (!state.has_pin) return;
    await api.lock(); await tick();
  });
  $("#chatForm").addEventListener("submit", (e) => { e.preventDefault(); const i = $("#chatInput"); send(i.value); i.value = ""; });
  $("#btnMic").addEventListener("click", () => listen());
  $("#objForm").addEventListener("submit", async (e) => { e.preventDefault(); const i = $("#objInput"); if (i.value.trim()) { await api.add_objective(i.value); i.value = ""; tick(); } });
  $("#searchForm").addEventListener("submit", (e) => { e.preventDefault(); const i = $("#searchInput"); if (i.value.trim()) { send("search " + i.value); i.value = ""; } });
  document.querySelectorAll(".quick button").forEach((b) => b.addEventListener("click", async () => { await api.quick_timer(Number(b.dataset.min)); tick(); }));
  document.addEventListener("click", async (e) => {
    const t = e.target.closest("[data-cancel],[data-obj],[data-del-obj],[data-del-rem],[data-key]");
    if (!t) return;
    if (t.dataset.key) return pinKey(t.dataset.key);
    if (t.dataset.cancel) await api.cancel_timer(Number(t.dataset.cancel));
    else if (t.dataset.delObj) { e.stopPropagation(); await api.delete_objective(Number(t.dataset.delObj)); }
    else if (t.dataset.obj) await api.toggle_objective(Number(t.dataset.obj));
    else if (t.dataset.delRem) await api.delete_reminder(Number(t.dataset.delRem));
    tick();
  });
  $("#pinInput").addEventListener("input", (e) => { const v = e.target.value.replace(/\D/g, ""); e.target.value = ""; for (const c of v) pinKey(c); });
  document.addEventListener("keydown", (e) => {
    if (document.body.classList.contains("locked") && mode === "full") {
      if (e.key === "Enter") { e.preventDefault(); pinKey("ok"); }
      else if (e.key === "Backspace") { e.preventDefault(); pinKey("del"); }
      return;
    }
    if (e.key === "Escape" && listening) { api.cancel_listening(); return; }
    if (e.key === "Escape" && mode === "full") {
      if (document.body.classList.contains("speaking")) stopSpeaking(); else collapse();
    }
    if (e.ctrlKey && e.code === "Space") { e.preventDefault(); if (e.shiftKey) listen(); else window.ultron.hotkey(); }
  });
}

/* ------------------------------------------------------------------ demo mode (browser preview only) */
class DemoApi {
  constructor() {
    const now = Date.now() / 1000, p = new URLSearchParams(location.search);
    this.locked = p.get("mode") === "lock"; this.hasPin = p.get("mode") !== "setup";
    this.msgs = [
      [1, "user", "Ultron, ouvre Spotify et mets ma playlist focus.", "voice", null, now - 360],
      [2, "ultron", "Bien sûr, monsieur. Spotify est ouvert, la playlist « Focus » est en lecture.", "typed", "launched Spotify · playlist Focus", now - 355],
      [3, "user", "Set a 25 minute timer and remind me to drink water.", "typed", null, now - 10],
      [4, "ultron", "Done, sir. Timer set for 25 minutes. I'll remind you to drink water at " + hhmm(now + 1490) + ".", "typed", "timer 25:00 · reminder", now - 9],
    ].map(([id, role, text, source, action, ts]) => ({ id, role, text, source, action, ts }));
    this.objs = [{ id: 1, text: "Morning workout", done: 1 }, { id: 2, text: "Read 30 pages", done: 1 }, { id: 3, text: "Finish chapter 4", done: 0 }, { id: 4, text: "Learn 20 new words", done: 0 }];
    this.timers = [{ id: 1, label: "25 minutes timer", total: 1500, end: now + 1491 }];
    this.rems = [{ id: 1, text: "Drink water", due: now + 1490 }, { id: 2, text: "Gym bag", due: now + 36000 }, { id: 3, text: "Call grandma", due: now + 3 * 86400 }, { id: 4, text: "Mom's birthday", due: now + 20 * 86400 }];
  }
  async get_state(after) {
    const now = Date.now() / 1000;
    return {
      now, mode, locked: this.locked, has_pin: this.hasPin, pin_blocked_for: 0,
      timers: this.timers.map((t) => ({ ...t, remaining: t.end - now })),
      objectives: this.objs, reminders: this.rems,
      messages: this.msgs.filter((m) => m.id > after), events: [],
      weather: { cities: [
        { name: "Rabat", temp: 17, humidity: 72, wind: 14, desc_en: "Partly cloudy", tomorrow_min: 10, tomorrow_max: 18 },
        { name: "Salé", temp: 16, humidity: 78, wind: 15, desc_en: "Light rain", tomorrow_min: 9, tomorrow_max: 18 }] },
      searches: [{ text: "Match Raja ce soir ?", ts: now - 4000 }, { text: "Price of RTX 5060 Morocco", ts: now - 9000 }],
      activity: [{ text: "Opened Spotify", ts: now - 355 }, { text: "Unknown voice → ignored", ts: now - 6000 }, { text: "Started with Windows", ts: now - 9800 }],
      brain: { status: "ready", model: "qwen2.5-3b-instruct-q4_k_m" }, memory_count: 12,
      voice: { status: "ready", voices: { en: "en_GB-alan-medium", fr: "fr_FR-tom-medium" } },
      listen: { status: "ready", state: "idle", model: "small" },
      system: { cpu: 41, ram_used: 5.6, ram_total: 7.9 }, speak: false,
    };
  }
  async send_message(text, source) {
    const now = Date.now() / 1000, id = this.msgs.length + 1;
    this.msgs.push({ id, role: "user", text, source: source || "typed", ts: now });
    this.msgs.push({ id: id + 1, role: "ultron", text: "(Demo mode) In the real app my local brain answers here, sir.", source: "typed", ts: now });
    return { ok: true, reply: "", lang: "en" };
  }
  async start_listening() { this.lseq = (this.lseq || 0) + 1; this.lt = Date.now(); return { ok: true, seq: this.lseq }; }
  async listen_status() {
    const t = Date.now() - this.lt;
    if (t < 2200) return { state: "listening", level: 0.3 + 0.5 * Math.abs(Math.sin(t / 130)), seq: this.lseq, result: null };
    if (t < 3000) return { state: "transcribing", level: 0, seq: this.lseq, result: null };
    return { state: "idle", level: 0, seq: this.lseq, result: { seq: this.lseq, reason: "ok", text: "Ultron, quelle est la météo demain ?", lang: "fr" } };
  }
  async stop_listening() { this.lt -= 2200; } async cancel_listening() {}
  async say() { return false; } async stop_speaking() {} async voice_level() { return { speaking: false, level: 0 }; }
  async expand() {} async collapse() {} async greeting() { return { lang: "en", text: "Hello, sir." }; }
  async lock() { this.locked = true; } async unlock() { this.locked = false; return { ok: true }; } async set_pin() { this.hasPin = true; return { ok: true }; }
  async quick_timer(m) { this.timers.push({ id: Date.now(), label: `${m} min timer`, total: m * 60, end: Date.now() / 1000 + m * 60 }); }
  async cancel_timer(id) { this.timers = this.timers.filter((t) => t.id !== id); }
  async add_objective(text) { this.objs.push({ id: Date.now(), text, done: 0 }); }
  async toggle_objective(id) { const o = this.objs.find((x) => x.id === id); if (o) o.done = o.done ? 0 : 1; }
  async delete_objective(id) { this.objs = this.objs.filter((x) => x.id !== id); }
  async delete_reminder(id) { this.rems = this.rems.filter((x) => x.id !== id); }
}

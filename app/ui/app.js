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
  // the Rust app logs where the start time goes (window, page, first call): ultron.exe --check-window
  if (window.__TAURI_INTERNALS__) {
    const nav = performance.getEntriesByType("navigation")[0];
    api.ui_timing(performance.timeOrigin, nav ? nav.domContentLoadedEventEnd : 0, performance.now()).catch(() => {});
  }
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

async function expand(opts = {}) {
  if (mode === "full") return;
  await api.expand();
  setMode("full");
  if (opts.greet === false) { scrollChat(); return; }
  const g = await api.greeting();
  const st = $("#orbState");
  st.textContent = g.text; st.classList.add("greet");
  speak(g.brief || g.text, g.lang);           // first time today: the briefing (it is also in the chat)
  setTimeout(() => { st.classList.remove("greet"); setOrbLabel(); }, 3500);
  if (g.brief) { await tick(); scrollChat(); }
  if (!(state && state.locked) && state && state.has_pin) setTimeout(() => $("#chatInput").focus(), 300);
  scrollChat();
}
async function collapse() {
  await api.collapse();
  setMode("bar");
}
window.ultron = {
  hotkey: async () => { await expand(); $("#chatInput").focus(); },
  listen: () => listen(),
  /* step 5: pushed by Python the moment "Ultron" is heard */
  wake: async (p) => {
    if (p.unlocked) await voiceUnlocked(!p.text);
    if (p.mode === "command" && p.text) { if (mode === "bar") setBarStatus("Thinking…"); await send(p.text, "voice"); setBarStatus(""); }
    else listen({ fromWake: true });
  },
  /* an unknown voice: shut the dashboard; after the last strike open it locked (PIN only) */
  intruder: async (p) => {
    await stopSpeaking();
    beep(220);
    await tick();
    if (p.final) {
      await expand({ greet: false }); await tick();
      toast(`Voice not recognised ${p.strikes} times. PIN required. · Voix non reconnue, code PIN requis.`);
    } else {
      if (mode === "full") await collapse();
      setBarStatus(`Unknown voice · ${p.strikes}/${p.max}`);
    }
  },
};
async function voiceUnlocked(sayIt) {
  await tick();
  await expand({ greet: false });
  if (sayIt) speak("Welcome back, sir.", "en"); else toast("Welcome back, sir. · Bon retour, monsieur.");
}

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
  renderAgenda();
  renderWeather();
  renderLists();
  renderMessages(state.messages || []);
  renderFooter();
  renderGuard();
  renderMusic();
  renderLinks();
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
  const items = agendaItems();
  if (week.dataset.key !== key + items.length) {
    week.dataset.key = key + items.length;
    const days = new Set(items.map((r) => new Date(r.ts * 1000).toDateString()));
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
}

/* agenda: Google Calendar events (red dot) and Ultron's reminders, in order */
function agendaItems() {
  const ev = ((state.calendar || {}).events || []).map((e) => ({ ts: e.start, text: e.title, g: true, all: e.all_day }));
  const rs = (state.reminders || []).map((r) => ({ ts: r.due, text: r.text }));
  return [...ev, ...rs].sort((a, b) => a.ts - b.ts);
}
function renderAgenda() {
  const items = agendaItems(), box = $("#agenda");
  const sig = JSON.stringify(items) + new Date(state.now * 1000).getDate();
  if (box.dataset.sig === sig) return;
  box.dataset.sig = sig;
  const when = (x) => {
    if (!x.all) return dayLabel(x.ts);
    const l = dayLabel(x.ts);
    return /^(Today|Tomorrow)/.test(l) ? `${l.split(" ")[0]} · all day` : l.replace(/ \d\d:\d\d$/, "");
  };
  box.innerHTML = items.length ? items.slice(0, 6).map((x) =>
    `<div class="row"><span>${when(x)}</span><b>${x.g ? '<i class="agenda-g" title="Google Calendar"></i>' : ""}${esc(x.text)}</b></div>`).join("")
    : `<div class="empty">Nothing planned. Say “add dentist tomorrow at 15:00 to my calendar”.</div>`;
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
  const busyNow = s.some((x) => x.status === "searching" || x.status === "reading");
  if (busyNow !== document.body.classList.contains("searching")) {
    document.body.classList.toggle("searching", busyNow);
    setOrbLabel();
    if (mode === "bar" && !listening) setBarStatus(busyNow ? "Searching the web…" : "");
  }
  const sig = JSON.stringify([s, a]);
  if ($("#searches").dataset.sig === sig) return;
  $("#searches").dataset.sig = sig;
  $("#searches").innerHTML = s.length ? s.map(searchItem).join("")
    : `<div class="empty">Say “Ultron, search …” or type below: he reads you the answer.</div>`;
  $("#activity").innerHTML = a.length ? a.map((x) => `<div class="row"><span>${esc(x.text)}</span><span>${hhmm(x.ts)}</span></div>`).join("")
    : `<div class="empty">Opened apps, phone messages and security events appear here.</div>`;
}

const openSearches = new Set();
function searchItem(x) {
  const n = (x.sources || []).length;
  let body;
  if (x.status === "searching") body = `<span class="srch-wait">Searching the web…</span>`;
  else if (x.status === "reading") body = `<span class="srch-wait">Reading ${n} source${n === 1 ? "" : "s"}…</span>`;
  else body = esc(x.answer || "");
  const src = (x.sources || []).slice(0, 4).map((r) =>
    `<button type="button" class="srch-src" data-src="${esc(r.url)}" title="${esc(r.title)}">${esc(r.source)}</button>`).join("");
  return `<div class="srch ${esc(x.status)} ${openSearches.has(x.id) ? "open" : ""}" data-sid="${x.id}">
    <div class="srch-q"><b>${esc(x.text)}</b><span>${hhmm(x.ts)}</span></div>
    <div class="srch-a">${body}</div>${src && x.status === "done" ? `<div class="srch-links">${src}</div>` : ""}</div>`;
}

function renderMessages(msgs) {
  const box = $("#messages");
  let added = false;
  for (const m of msgs) {
    lastMsgId = Math.max(lastMsgId, m.id);
    if (shown.has(m.id)) continue;
    shown.add(m.id);
    const who = m.role === "user" ? `You · ${m.source === "voice" ? "🎙 voice" : m.source === "phone" ? "📱 phone" : "⌨ typed"}` : "Ultron";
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
  const AI_NAME = { chatgpt: "ChatGPT", claude: "Claude", local: "This PC" };
  const said = b.source && b.source !== "local" ? ` · last answer ${AI_NAME[b.source] || b.source}` : "";
  const on = b.status === "ready" || (b.next && b.next !== "local");
  $("#ftBrain").innerHTML = `<i class="dot ${on ? "" : "dim"}"></i>${esc(label)}${esc(said)} · ${state.memory_count || 0} memories`;
  renderAiChip();
  const v = state.voice || {};
  const vl = { ready: "Deep voice · FR + EN", loading: "Voice loading…", not_installed: "Deep voice not installed · run setup", error: "Voice error", off: "Voice off", idle: "Voice idle" }[v.status] || "Voice —";
  $("#ftVoice").innerHTML = `<i class="dot ${v.status === "ready" ? "" : "dim"}"></i>${esc(vl)}`;
  $("#ftVoice").title = v.error || "";
  const ears = state.listen || {};
  const el = { ready: `Ears · Whisper ${ears.model || ""} · FR + EN`, loading: "Ears loading…", not_installed: "Voice input not installed", error: "Microphone / ears error", off: "Voice input off", idle: "Ears idle" }[ears.status] || "Ears —";
  const g = state.guard || {};
  const wakeTxt = g.status === "ready" ? " · say “Ultron”" : "";
  $("#ftEars").innerHTML = `<i class="dot ${ears.status === "ready" ? "" : "dim"}"></i>${esc(el + wakeTxt)}`;
  $("#ftEars").title = ears.error || "";
}

/* ------------------------------------------------------------------ lock */
let pin = "", pinStage = "unlock", firstPin = "";
function renderLock() {
  const needSetup = !state.has_pin;
  const locked = needSetup || state.locked;
  document.body.classList.toggle("locked", locked);
  document.body.classList.toggle("voice-unlock", !!(locked && !needSetup && state.voice_unlock));
  if (!locked) { pinStage = "unlock"; return; }
  if (needSetup && pinStage === "unlock") { pinStage = "create"; pin = ""; }
  const T = $("#lockTitle"), S = $("#lockSub"), H = $("#lockHint");
  if (pinStage === "create") {
    T.textContent = "WELCOME, SIR"; S.textContent = "FIRST START · PREMIER DÉMARRAGE"; H.textContent = "CREATE YOUR PIN (4–8 DIGITS) · CRÉEZ VOTRE CODE";
  } else if (pinStage === "confirm") {
    T.textContent = "CONFIRM PIN"; S.textContent = "ONE MORE TIME · ENCORE UNE FOIS"; H.textContent = "RETYPE YOUR PIN · RETAPEZ LE CODE";
  } else {
    const why = state.lock_reason, mx = state.max_strikes || 3;
    T.textContent = "ULTRON · LOCKED";
    S.textContent = why === "strikes" ? `VOICE NOT RECOGNISED ${mx} TIMES · VOIX NON RECONNUE`
      : why === "voice" ? "UNKNOWN VOICE · VOIX INCONNUE"
      : why === "start" ? "SECURE START · DÉMARRAGE SÉCURISÉ" : "LOCKED BY OWNER · VERROUILLÉ";
    H.textContent = listening ? "LISTENING… · J'ÉCOUTE…"
      : state.voice_unlock ? "SAY “ULTRON” OR ENTER PIN · DITES « ULTRON »"
      : "ENTER PIN TO UNLOCK · ENTREZ LE CODE PIN";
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
    if (r && r.ok) {
      lang = r.lang;
      if (r.action === "dashboard" && mode !== "full") expand();
      else if (r.action === "collapse") { if (mode === "full") collapse(); }
      else if (!r.silent) speak(r.reply, r.lang);
    }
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

async function listen(opts = {}) {
  const now = Date.now();
  if (now - lastListenCall < 400) return;           // the same key press can arrive twice
  lastListenCall = now;
  if (listening) { await api.stop_listening(); return; } // second press = "I'm done talking"
  if (busy) return;
  const ears = (state && state.listen) || {};
  if (state && state.locked && !(opts.fromWake || state.voice_unlock)) return;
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
  if (document.body.classList.contains("locked")) $("#lockHint").textContent = "LISTENING… · J'ÉCOUTE…";
  beep(660);
  let result = null;
  while (true) {
    let st;
    try { st = await api.listen_status(); } catch (e) { break; }
    const lvl = st.level || 0;
    voiceLevel = lvl;
    const ring = $("#micRing"); if (ring) ring.style.transform = `scale(${1 + lvl * 0.5})`;
    if (st.state === "transcribing" && !document.body.classList.contains("understanding")) {
      document.body.classList.remove("listening"); document.body.classList.add("understanding", "thinking");
      setOrbLabel("UNDERSTANDING"); setBarStatus("…"); beep(520);
    }
    if (st.state === "idle" && st.result && st.result.seq === r.seq) { result = st.result; break; }
    await sleep(80);
  }
  listening = false; voiceLevel = 0;
  document.body.classList.remove("listening", "understanding", "thinking");
  setOrbLabel(); setBarStatus("");
  if (!result) return;
  if (result.unlocked) await voiceUnlocked(!result.text);
  if (result.reason === "unknown_voice") {
    return;                                   // Python already told the dashboard (intruder)
  } else if (result.reason === "locked") {
    toast("I'm locked, sir. Please enter your PIN. · Entrez votre code PIN.");
    await tick();
  } else if (result.reason === "ok" && result.text) {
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

function quiet() { return !!(state && state.sounds === false); }
function beep(freq) {
  if (quiet()) return;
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
// read by crystal.js every frame: loudness of Ultron's voice or of your microphone (null = unknown)
window.ultronLevel = () => (following || listening ? voiceLevel : null);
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
    const core = document.querySelector("#orb:not(.crystal) .core");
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
  el.textContent = txt || (document.body.classList.contains("speaking") ? "SPEAKING"
    : document.body.classList.contains("searching") ? "SEARCHING THE WEB" : "STANDING BY");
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
  if (quiet()) return;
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

/* ------------------------------------------------------------------ voice ID (step 5) */
function renderGuard() {
  const g = state.guard || {}, chip = $("#chipVoice");
  let txt, on = false, setup = false;
  if (g.status === "off") txt = "Voice ID · off";
  else if (g.status === "not_installed") txt = "Voice ID · not installed";
  else if (g.status === "loading" || g.status === "idle") txt = "Voice ID · loading";
  else if (g.status === "error" || g.status === "mic_error") txt = "Voice ID · mic error";
  else if (!g.enrolled) { txt = "Voice ID · set up"; setup = true; }
  else { txt = "Voice ID · on"; on = true; }
  chip.innerHTML = `<i class="dot ${on ? "" : "dim"}"></i>${esc(txt)}`;
  chip.classList.toggle("setup", setup);
  chip.title = g.error || "Set up or test your voice ID";
  if (mode === "bar" && state.locked && !listening && !busy && !$("#barStatus").textContent)
    setBarStatus(state.lock_reason === "strikes" ? "Locked · PIN" : "Locked · say “Ultron”");
  if (mode === "bar" && !state.locked && /^Locked|^Unknown voice/.test($("#barStatus").textContent)) setBarStatus("");
}

const vid = { stage: "pin", prompts: [], idx: 0, seq: 0, timer: null };
function openVoiceId() {
  const g = (state && state.guard) || {};
  if (state.locked) return;
  if (g.status === "not_installed") return toast("Voice ID isn't installed yet, sir. Run setup.bat. · Lancez setup.bat.");
  if (g.status !== "ready") return toast(g.error ? `Voice ID problem, sir: ${g.error}` : "Voice ID is still loading, sir.");
  stopSpeaking();
  document.body.classList.add("vid-open");
  vidSet(state.has_pin ? "pin" : "intro");
}
function closeVoiceId() {
  clearTimeout(vid.timer);
  if (vid.stage !== "pin" && vid.stage !== "done") api.voiceid_cancel();
  document.body.classList.remove("vid-open");
  vid.stage = "pin";
}
function vidSteps() {
  $("#vidSteps").innerHTML = vid.prompts.map((_, i) =>
    `<i class="${(vid.done || [])[i] ? "done" : i === vid.idx && vid.stage === "record" ? "cur" : ""}"></i>`).join("");
}
function vidSet(stage, extra = {}) {
  vid.stage = stage;
  const card = $(".vid-card"), P = $("#vidPrompt"), H = $("#vidHint"), go = $("#vidGo"), orb = $("#vidOrb");
  const enrolled = !!(state.guard && state.guard.enrolled);
  card.classList.toggle("need-pin", stage === "pin");
  card.classList.toggle("can-forget", stage === "pin" && enrolled);
  orb.classList.remove("rec", "ok"); $("#vidErr").textContent = extra.err || "";
  go.disabled = false;
  if (stage !== "recording") P.classList.remove("word");
  if (stage === "pin" || stage === "intro") {
    vid.prompts = []; $("#vidSteps").innerHTML = "";
    P.textContent = enrolled ? "Record your voice again?" : "Teach Ultron your voice";
    H.textContent = "7 SHORT RECORDINGS · ABOUT 1 MINUTE · QUIET ROOM";
    go.textContent = "Start";
    if (stage === "pin") { $("#vidPin").value = ""; setTimeout(() => $("#vidPin").focus(), 50); }
  } else if (stage === "record") {
    const p = vid.prompts[vid.idx];
    P.textContent = p.kind === "wake" ? "Ultron" : `“${p.text}”`;
    P.classList.toggle("word", p.kind === "wake");
    H.textContent = p.kind === "wake" ? `SAY IT THE WAY YOU'LL CALL HIM · ${vid.idx + 1}/${vid.prompts.length}`
      : `READ IT ALOUD, NATURALLY · LISEZ À VOIX HAUTE · ${vid.idx + 1}/${vid.prompts.length}`;
    go.textContent = extra.err ? "Try again" : "Record";
    vidSteps();
  } else if (stage === "recording") {
    orb.classList.add("rec"); go.textContent = "Recording…"; go.disabled = true;
    $("#vidHint").textContent = "SPEAK NOW… · PARLEZ…";
  } else if (stage === "saving") {
    P.textContent = "Analysing your voice…"; H.textContent = "ONE MOMENT · UN INSTANT"; go.disabled = true; go.textContent = "…";
  } else if (stage === "done") {
    orb.classList.add("ok"); vidSteps();
    P.textContent = "Done, sir. I'll answer only to you.";
    H.textContent = extra.hint || "";
    go.textContent = "Close";
  }
}
async function vidGo() {
  if (vid.stage === "done") return closeVoiceId();
  if (vid.stage === "pin" || vid.stage === "intro") {
    const r = await api.voiceid_begin($("#vidPin").value);
    if (!r.ok) return vidSet(vid.stage, { err: r.error === "wrong_pin" ? "WRONG PIN · CODE INCORRECT" : String(r.error).toUpperCase() });
    vid.prompts = r.prompts; vid.idx = 0; vid.done = r.prompts.map(() => false);
    return vidSet("record");
  }
  if (vid.stage !== "record") return;
  const r = await api.voiceid_record(vid.idx);
  if (!r.ok) return vidSet("record", { err: String(r.error).toUpperCase() });
  vid.seq = r.seq; beep(660); vidSet("recording"); vidPoll();
}
async function vidPoll() {
  const st = await api.voiceid_status();
  $("#vidOrb span").style.transform = `scale(${1 + (st.level || 0) * 1.4})`;
  if (st.state === "recording" || !st.result || st.result.seq !== vid.seq) { vid.timer = setTimeout(vidPoll, 70); return; }
  $("#vidOrb span").style.transform = "";
  vid.done = st.done;
  const res = st.result;
  if (!res.ok) {
    const why = { too_short: "I DIDN'T HEAR ENOUGH · TRY AGAIN", too_long: "JUST THE WORD “ULTRON”, PLEASE", too_quiet: "TOO QUIET · A LITTLE LOUDER",
      mic_error: "MICROPHONE ERROR · CHECK WINDOWS PRIVACY SETTINGS" }[res.reason] || String(res.reason).toUpperCase();
    beep(220); return vidSet("record", { err: why });
  }
  const next = vid.done.findIndex((d) => !d);
  if (next === -1) return vidFinish();
  vid.idx = next; vidSet("record");
  $("#vidOrb").classList.add("ok");
  vid.timer = setTimeout(() => { if (vid.stage === "record") vidGo(); }, 900);   // flows on by itself
}
async function vidFinish() {
  vidSet("saving");
  const r = await api.voiceid_finish();
  if (!r.ok) { vid.idx = 0; return vidSet("record", { err: `COULD NOT SAVE: ${String(r.error).toUpperCase()}` }); }
  await tick();
  const kws = r.kws_hits >= 2 ? "BOTH WAKE DETECTORS KNOW YOUR “ULTRON”" : "WAKE WORD MATCHED TO YOUR OWN PRONUNCIATION";
  vidSet("done", { hint: `${kws} · VOICE MATCH ${(r.consistency * 100).toFixed(0)}%` });
  speak("Voice ID complete. From now on, I answer only to you, sir.", "en");
}
async function vidForget() {
  const r = await api.voiceid_forget($("#vidPin").value);
  if (!r.ok) return vidSet("pin", { err: "TYPE YOUR PIN FIRST · TAPEZ VOTRE CODE" });
  await tick(); closeVoiceId(); toast("Voice ID deleted, sir. · Empreinte vocale supprimée.");
}

/* ------------------------------------------------------------------ music + volume (step 6) */
let volTimer = null, volDragging = false;
function renderMusic() {
  const m = state.music || {}, v = state.volume || {}, np = $("#np");
  const chip = $("#chipSpotify");
  chip.innerHTML = `<i class="dot ${m.connected ? "" : "dim"}"></i>Spotify · ${m.connected ? "on" : "connect"}`;
  chip.classList.toggle("setup", !m.connected);
  np.classList.toggle("off", !m.connected);
  np.classList.toggle("playing", !!m.playing);
  let title, sub;
  if (!m.connected) { title = "Spotify"; sub = "Not connected · click to connect · media keys work"; }
  else if (!m.track) { title = "Nothing playing"; sub = "Say “Ultron, play my Focus playlist”"; }
  else { title = m.track; sub = [m.artist, m.device].filter(Boolean).join(" · "); }
  $("#npTitle").textContent = title; $("#npSub").textContent = sub;
  const art = $("#npArt"), url = m.connected && /^https:\/\//.test(m.art || "") ? m.art : "";
  if (art.dataset.url !== url) {
    art.dataset.url = url;
    art.style.backgroundImage = url ? `url("${url.replace(/["\\]/g, "")}")` : "";
    art.classList.toggle("has-art", !!url);
  }
  $("#npProg").style.width = m.connected && m.duration ? `${Math.min(100, (m.progress / m.duration) * 100)}%` : "0";
  const slider = $("#npVol"), known = v.level !== null && v.level !== undefined;
  slider.disabled = !known;
  np.classList.toggle("muted", !!v.muted);
  if (known && !volDragging && !volTimer) { slider.value = v.level; slider.style.setProperty("--v", `${v.level}%`); }
  $("#npPct").textContent = known ? (v.muted ? "mute" : `${volDragging ? slider.value : v.level}%`) : "--";
}
async function mediaButton(cmd) {
  const r = await api.media_button(cmd);
  if (r && !r.ok && r.error) toast({ no_keys: "Media keys aren't available here, sir.", not_connected: "Connect Spotify first, sir.",
    premium: "Spotify needs Premium for that, sir.", offline: "I can't reach Spotify, sir.", no_device: "Spotify isn't open on any device, sir." }[r.error]
    || "Spotify refused that, sir.");
  setTimeout(tick, 350);
}
function onVolume(e) {
  const val = Number(e.target.value);
  e.target.style.setProperty("--v", `${val}%`);
  $("#npPct").textContent = `${val}%`;
  clearTimeout(volTimer);
  volTimer = setTimeout(async () => { await api.volume_set(val); volTimer = null; }, 90);
}

const spm = { stage: "setup", timer: null };
async function openSpotify() {
  if (state.locked) return;
  document.body.classList.add("spm-open");
  const st = await api.spotify_status();
  $("#spmUri").textContent = st.redirect_uri || "http://127.0.0.1:8765/callback";
  spmSet(st.connected ? "connected" : "setup");
  if (!st.connected) setTimeout(() => $("#spmId").focus(), 60);
}
function closeSpotify() {
  clearTimeout(spm.timer);
  if (spm.stage === "waiting") api.spotify_cancel();
  document.body.classList.remove("spm-open");
}
function spmSet(stage, extra = {}) {
  spm.stage = stage;
  const card = $(".sp-card"), go = $("#spmGo"), orb = $("#spmOrb");
  card.classList.toggle("busy", stage === "waiting");
  card.classList.toggle("ok", stage === "connected" || stage === "done");
  orb.classList.toggle("wait", stage === "waiting");
  orb.classList.toggle("ok", stage === "connected" || stage === "done");
  $("#spmErr").textContent = extra.err || "";
  go.disabled = false;
  $("#spmCancel").style.display = stage === "connected" || stage === "done" ? "none" : "";
  if (stage === "setup") {
    $("#spmHint").textContent = "ONE TIME ONLY · YOUR LOGIN STAYS ON THIS PC";
    go.textContent = "Connect";
  } else if (stage === "waiting") {
    $("#spmMsg").textContent = "Approve Ultron in your browser…";
    $("#spmHint").textContent = "A SPOTIFY PAGE OPENED · CLICK “AGREE” · « ACCEPTER »";
    go.textContent = "Waiting…"; go.disabled = true;
  } else {
    $("#spmMsg").textContent = stage === "done" ? "Connected, sir." : "Spotify is connected, sir.";
    $("#spmHint").textContent = "TRY: “ULTRON, PLAY MY FOCUS PLAYLIST”";
    go.textContent = "Close";
  }
}
const SPM_ERR = {
  bad_client_id: "THAT ISN'T A CLIENT ID · 32 LETTERS AND DIGITS", port_busy: "PORT 8765 IS BUSY · CLOSE THE OTHER APP, OR CHANGE redirect_uri IN settings.yaml",
  missing_spotipy: "SPOTIFY SUPPORT IS NOT INSTALLED · RUN setup.bat AGAIN", timeout: "NO ANSWER FROM THE BROWSER · TRY AGAIN",
  access_denied: "ACCESS NOT GRANTED", denied: "ACCESS NOT GRANTED", locked: "UNLOCK ULTRON FIRST",
  token: "SPOTIFY REFUSED THE LOGIN · CHECK THE REDIRECT URI (STEP 2) AND THE CLIENT ID",
};
async function spmGo() {
  if (spm.stage === "connected" || spm.stage === "done") return closeSpotify();
  if (spm.stage !== "setup") return;
  const r = await api.spotify_connect($("#spmId").value.trim());
  if (!r.ok) return spmSet("setup", { err: SPM_ERR[r.error] || String(r.error).toUpperCase() });
  spmSet("waiting"); spmPoll();
}
async function spmPoll() {
  const st = await api.spotify_connect_status();
  if (st.stage === "waiting") { spm.timer = setTimeout(spmPoll, 800); return; }
  if (st.stage === "done") {
    spmSet("done"); await tick();
    speak("Spotify is connected, sir. Just ask for your music.", "en");
    return;
  }
  if (spm.stage === "waiting") spmSet("setup", { err: SPM_ERR[st.error] || String(st.error || "ERROR").toUpperCase() });
}
async function spmForget() {
  await api.spotify_disconnect(); await tick();
  spmSet("setup"); toast("Spotify disconnected, sir. · Spotify déconnecté.");
}
async function copyUri() {
  const txt = $("#spmUri").textContent;
  try { await navigator.clipboard.writeText(txt); }
  catch (e) { const r = document.createRange(); r.selectNodeContents($("#spmUri")); const s = getSelection(); s.removeAllRanges(); s.addRange(r); document.execCommand("copy"); }
  $("#spmCopy").textContent = "Copied ✓"; setTimeout(() => { $("#spmCopy").textContent = "Copy"; }, 1600);
}

/* ------------------------------------------------------------------ phone + Google Calendar (step 8) */
function renderLinks() {
  const ph = state.phone || {}, cal = state.calendar || {};
  const chip = $("#chipPhone");
  const phTxt = !ph.connected ? "connect" : ph.problem === "offline" ? "offline" : ph.problem ? "check" : "on";
  const phHtml = `<i class="dot ${ph.connected && !ph.problem ? "" : "dim"}"></i>Phone · ${phTxt}`;
  if (chip.innerHTML !== phHtml) chip.innerHTML = phHtml;
  chip.classList.toggle("setup", !ph.connected);
  const tag = $("#calTag");
  const txt = !cal.connected ? "Google · connect" : cal.problem === "auth" ? "Google · sign in again"
    : cal.problem === "api_disabled" ? "Google · API off" : cal.problem === "offline" ? "Google · offline" : "Google · synced";
  if (tag.textContent !== txt) tag.textContent = txt;
  tag.classList.toggle("setup", !cal.connected);
  tag.classList.toggle("warn", !!(cal.connected && cal.problem));
}

/* a set-up window: Telegram (tgm) or Google (gcm). Both follow setup -> waiting -> done. */
function makeSetup(key, o) {
  const m = { stage: "setup", timer: null };
  const el = (id) => $(`#${key}${id}`);
  const set = (stage, extra = {}) => {
    m.stage = stage;
    const card = el("Card"), go = el("Go"), orb = el("Orb");
    card.classList.toggle("busy", stage === "waiting");
    card.classList.toggle("ok", stage === "connected" || stage === "done");
    orb.classList.toggle("wait", stage === "waiting");
    orb.classList.toggle("ok", stage === "connected" || stage === "done");
    el("Err").textContent = extra.err || "";
    el("Cancel").style.display = stage === "connected" || stage === "done" ? "none" : "";
    go.disabled = stage === "waiting";
    go.textContent = stage === "setup" ? "Connect" : stage === "waiting" ? "Waiting…" : "Close";
    el("Hint").textContent = o.hint(stage, extra);
    if (stage === "waiting") el("Msg").textContent = o.waitMsg;
    if (stage === "connected" || stage === "done") el("Msg").textContent = o.doneMsg;
    if (o.onSet) o.onSet(stage, extra);
  };
  const close = () => {
    clearTimeout(m.timer);
    if (m.stage === "waiting") o.cancel();
    document.body.classList.remove(`${key}-open`);
  };
  const poll = async () => {
    const st = await o.status();
    if (st.stage === "waiting") { m.timer = setTimeout(poll, 800); return; }
    if (st.stage === "done") { set("done", st); await tick(); speak(o.spoken, "en"); return; }
    if (m.stage === "waiting") set("setup", { err: o.errors[st.error] || String(st.error || "ERROR").toUpperCase() });
  };
  const go = async () => {
    if (m.stage === "connected" || m.stage === "done") return close();
    if (m.stage !== "setup") return;
    const r = await o.connect();
    if (!r.ok) return set("setup", { err: o.errors[r.error] || String(r.error).toUpperCase() });
    set("waiting", r); poll();
  };
  const open = async () => {
    if (state.locked) return;
    document.body.classList.add(`${key}-open`);
    const st = await o.info();
    set(st.connected ? "connected" : "setup", st);
    if (!st.connected && o.focus) setTimeout(() => $(o.focus).focus(), 60);
  };
  el("Go").addEventListener("click", go);
  el("Cancel").addEventListener("click", close);
  el("Forget").addEventListener("click", async () => { await o.forget(); await tick(); set("setup"); toast(o.forgotten); });
  return { open, close, go, isOpen: () => document.body.classList.contains(`${key}-open`) };
}

/* ------------------------------------------------------------------ AI: ChatGPT, then Claude, then this PC */
const AI_LABEL = { chatgpt: "ChatGPT", claude: "Claude", local: "This PC" };
function renderAiChip() {
  const b = state.brain || {}, next = b.next || "local";
  const ok = next !== "local" || b.status === "ready";
  const html = `<i class="dot ${ok ? "" : "dim"}"></i>AI · ${esc(AI_LABEL[next] || next)}`;
  const chip = $("#chipAi");
  if (chip.innerHTML !== html) chip.innerHTML = html;
  chip.title = next === "local" ? "The brain on this PC answers. Click to add ChatGPT or Claude."
    : `${AI_LABEL[next]} answers. If it can't, the next AI in the list does.`;
}
const AI_STATES = {
  ready: ["Ready", "ok"], no_key: ["No key", ""], no_credit: ["No credit", "bad"], bad_key: ["Key refused", "bad"],
  busy: ["Busy", "bad"], offline: ["Offline", "bad"], limit: ["Monthly limit", "bad"], error: ["Error", "bad"],
  loading: ["Waking up", ""], not_installed: ["Not installed", "bad"],
};
const AI_ERRORS = {
  bad_key: "THAT DOESN'T LOOK LIKE AN API KEY · COPY THE WHOLE KEY", locked: "UNLOCK ULTRON FIRST", no_key: "SAVE A KEY FIRST",
  no_credit: "NO CREDIT LEFT ON THAT ACCOUNT", offline: "I CAN'T REACH IT · CHECK THE INTERNET", busy: "IT'S BUSY · TRY AGAIN IN A MINUTE",
  declined: "IT DECLINED TO ANSWER", error: "IT ANSWERED WITH AN ERROR",
};
const AI_KEY_HELP = {
  chatgpt: ["platform.openai.com → API keys (starts with sk-)", "openai_keys"],
  claude: ["console.anthropic.com → API keys (starts with sk-ant-)", "anthropic_keys"],
};
const tokens = (n) => n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : String(n || 0);
const wait = (s) => s >= 86400 ? `${Math.round(s / 86400)} d` : s >= 3600 ? `${Math.round(s / 3600)} h` : s >= 60 ? `${Math.round(s / 60)} min` : `${Math.round(s)} s`;
function renderAi(st) {
  const list = $("#aiList");
  const typing = {};
  list.querySelectorAll(".sp-input").forEach((i) => { typing[i.dataset.id] = i.value; });
  const focused = document.activeElement && document.activeElement.dataset ? document.activeElement.dataset.id : null;
  list.innerHTML = (st.order || []).map((a, i) => {
    const [txt, cls] = AI_STATES[a.state] || [a.state || "—", ""];
    const extra = a.state === "busy" || a.state === "offline" || a.state === "no_credit" || a.state === "limit"
      ? (a.retry_in > 0 && a.retry_in < 1e8 ? ` · retry in ${wait(a.retry_in)}` : "") : "";
    if (a.id === "local") {
      return `<div class="ai-row ${st.next === "local" ? "now" : ""}"><div class="ai-head"><b>${i + 1}</b>
        <span><strong>This PC</strong><small>${esc(a.model || "local brain")} · no internet needed · free</small></span>
        <em class="ai-state ${cls}">${esc(txt)}</em></div></div>`;
    }
    const [help, link] = AI_KEY_HELP[a.id] || ["", ""];
    const used = `${tokens(a.tokens_month)} tokens this month${a.monthly_limit ? ` / ${tokens(a.monthly_limit)}` : ""}`;
    return `<div class="ai-row ${st.next === a.id ? "now" : ""}" data-id="${esc(a.id)}"><div class="ai-head"><b>${i + 1}</b>
        <span><strong>${esc(a.label)}</strong><small>${esc(a.model)} · ${esc(used)}</small></span>
        <em class="ai-state ${cls}">${esc(txt + extra)}</em></div>
      <div class="ai-key">
        <input class="sp-input" type="password" data-id="${esc(a.id)}" maxlength="300" autocomplete="off" spellcheck="false"
          placeholder="${a.has_key ? "Key saved · paste to replace" : esc(help)}">
        <button class="vbtn small" data-act="save" type="button">Save</button>
        ${a.has_key ? `<button class="vbtn small" data-act="test" type="button">Test</button>
        <button class="vbtn small" data-act="remove" type="button">Remove</button>`
          : `<button class="vbtn small" data-link-ai="${esc(link)}" type="button">Get a key</button>`}
      </div>
      <div class="ai-detail">${a.state !== "ready" && a.state !== "no_key" ? esc(a.detail || "") : ""}</div></div>`;
  }).join("");
  list.querySelectorAll(".sp-input").forEach((i) => {
    if (typing[i.dataset.id]) i.value = typing[i.dataset.id];
    if (focused === i.dataset.id) i.focus();
  });
}
let aiTimer = null;
async function refreshAi() {
  if (!document.body.classList.contains("aim-open")) return;
  renderAi(await api.ai_status());
  aiTimer = setTimeout(refreshAi, 3000);
}
function openAi() {
  if (state.locked) return;
  if (typeof api.ai_status !== "function") { toast("ChatGPT and Claude come with the Rust version, sir."); return; }
  $("#aimErr").textContent = "";
  $("#aiList").innerHTML = "";
  document.body.classList.add("aim-open");
  clearTimeout(aiTimer);
  refreshAi();
}
function closeAi() { clearTimeout(aiTimer); document.body.classList.remove("aim-open"); }
async function aiAction(id, act, btn) {
  const input = $(`#aiList .sp-input[data-id="${id}"]`);
  $("#aimErr").textContent = "";
  if (act === "test") {
    btn.disabled = true; btn.textContent = "…";
    const r = await api.ai_test(id);
    btn.disabled = false; btn.textContent = "Test";
    if (r.ai) renderAi(r.ai);
    if (r.ok) toast(`${AI_LABEL[id]} answered: “${String(r.text || "").slice(0, 80)}”`);
    else $("#aimErr").textContent = `${AI_LABEL[id].toUpperCase()}: ${AI_ERRORS[r.error] || String(r.error || "ERROR").toUpperCase()}`;
  } else {
    const key = act === "remove" ? "" : (input ? input.value.trim() : "");
    if (act === "save" && !key) { if (input) input.focus(); return; }
    const r = await api.ai_set_key(id, key);
    if (!r.ok) { $("#aimErr").textContent = AI_ERRORS[r.error] || String(r.error || "ERROR").toUpperCase(); return; }
    if (input) input.value = "";
    renderAi(r.ai);
    toast(act === "remove" ? `${AI_LABEL[id]} key removed, sir.` : `${AI_LABEL[id]} key saved, sir.`);
  }
  await tick();
}
function bindAi() {
  $("#chipAi").addEventListener("click", openAi);
  $("#aimClose").addEventListener("click", closeAi);
  $("#aim").addEventListener("click", (e) => { if (e.target.id === "aim") closeAi(); });
  $("#aiList").addEventListener("click", (e) => {
    const b = e.target.closest("button");
    if (!b) return;
    if (b.dataset.linkAi) return api.open_link(b.dataset.linkAi);
    const row = b.closest(".ai-row");
    if (row && b.dataset.act) aiAction(row.dataset.id, b.dataset.act, b);
  });
  $("#aiList").addEventListener("keydown", (e) => {
    e.stopPropagation();
    if (e.key === "Enter" && e.target.classList.contains("sp-input")) { e.preventDefault(); aiAction(e.target.dataset.id, "save"); }
    if (e.key === "Escape") closeAi();
  });
}

/* step 9: settings (gear button) */
const SET_ERRORS = {
  windows_only: "STARTING WITH WINDOWS ONLY WORKS ON WINDOWS",
  no_pin: "SET A PIN FIRST (LOCK BUTTON) · CRÉEZ D'ABORD UN CODE PIN",
  no_phone: "CONNECT YOUR PHONE FIRST (PHONE, AT THE TOP)",
  locked: "UNLOCK ULTRON FIRST", bad_value: "THAT VALUE ISN'T ALLOWED", failed: "WINDOWS REFUSED THE CHANGE",
};
function renderSettings(st) {
  const off = {
    autostart: !st.autostart_available && "Windows only",
    phone_briefing: !st.phone && "Connect your phone first",
    lock_on_start: !st.has_pin && "Set a PIN first",
  };
  document.querySelectorAll("#setm .set-row").forEach((row) => {
    const k = row.dataset.key, box = row.querySelector("input[type=checkbox]");
    box.checked = !!st[k];
    box.disabled = !!off[k] && !st[k];
    row.classList.toggle("off", box.disabled);
    row.title = box.disabled ? off[k] : "";
  });
  if (document.activeElement !== $("#setTime")) $("#setTime").value = st.brief_time || "07:30";
}
async function openSettings() {
  if (state.locked) return;
  $("#setmErr").textContent = "";
  renderSettings(await api.settings_get());
  document.body.classList.add("setm-open");
}
function closeSettings() { document.body.classList.remove("setm-open"); }
async function changeSetting(key, value) {
  const r = await api.settings_set(key, value);
  $("#setmErr").textContent = r.ok ? "" : SET_ERRORS[r.error] || String(r.error || "ERROR").toUpperCase();
  if (r.settings) renderSettings(r.settings);
  await tick();
  if (r.ok && key === "sounds" && value) beep(660);
  if (r.ok && key === "speak" && value) speak("Very well, sir.", "en");
}
function bindSettings() {
  $("#btnSettings").addEventListener("click", openSettings);
  $("#setmClose").addEventListener("click", closeSettings);
  $("#setm").addEventListener("click", (e) => { if (e.target.id === "setm") closeSettings(); });
  document.querySelectorAll("#setm .set-row input[type=checkbox]").forEach((box) =>
    box.addEventListener("change", () => changeSetting(box.closest(".set-row").dataset.key, box.checked)));
  $("#setTime").addEventListener("change", (e) => { if (e.target.value) changeSetting("brief_time", e.target.value); });
  $("#setmBrief").addEventListener("click", () => { closeSettings(); send("brief me"); });
  $("#setmData").addEventListener("click", () => api.open_data_folder());
}

let phoneSetup, calSetup;
function bindSetups() {
  phoneSetup = makeSetup("tgm", {
    info: () => api.phone_status(), connect: () => api.phone_connect($("#tgmToken").value.trim()),
    status: () => api.phone_pair_status(), cancel: () => api.phone_cancel(), forget: () => api.phone_disconnect(),
    focus: "#tgmToken", waitMsg: "", doneMsg: "Your phone is connected, sir.",
    spoken: "Your phone is connected, sir. I've sent you a message.",
    forgotten: "Phone disconnected, sir. · Téléphone déconnecté.",
    hint: (stage) => stage === "setup" ? "ONE TIME ONLY · ONLY YOUR CHAT CAN TALK TO ULTRON"
      : stage === "waiting" ? "WAITING FOR YOUR MESSAGE · THE CODE WORKS 15 MINUTES" : "TRY: “ULTRON, SEND THAT TO MY PHONE”",
    onSet: (stage, x) => {
      if (stage === "waiting") { $("#tgmCode").textContent = x.code || "------"; $("#tgmBot").textContent = x.bot ? "@" + x.bot : "your bot"; }
    },
    errors: { bad_token: "THAT TOKEN WAS REFUSED · COPY THE WHOLE LINE FROM BOTFATHER", offline: "I CAN'T REACH TELEGRAM · CHECK THE INTERNET",
      timeout: "THE CODE EXPIRED · CLICK CONNECT AGAIN", locked: "UNLOCK ULTRON FIRST", refused: "TELEGRAM REFUSED · TRY AGAIN" },
  });
  calSetup = makeSetup("gcm", {
    info: () => api.calendar_status(), connect: () => api.calendar_connect($("#gcmId").value.trim(), $("#gcmSecret").value.trim()),
    status: () => api.calendar_connect_status(), cancel: () => api.calendar_cancel(), forget: () => api.calendar_disconnect(),
    waitMsg: "Approve Ultron in your browser…", doneMsg: "Google Calendar is connected, sir.",
    spoken: "Google Calendar is connected, sir. Your agenda is on the dashboard.",
    forgotten: "Google Calendar disconnected, sir. · Google Agenda déconnecté.",
    hint: (stage) => stage === "setup" ? "ABOUT 10 MINUTES · ONE TIME · YOUR LOGIN STAYS ON THIS PC"
      : stage === "waiting" ? "“GOOGLE HASN'T VERIFIED THIS APP”? IT'S YOURS: ADVANCED → GO TO ULTRON" : "TRY: “WHAT'S ON MY CALENDAR TOMORROW?”",
    onSet: (stage, x) => {
      if (stage !== "setup") return;
      const f = $("#gcmFile").parentElement;
      const found = x.download, saved = x.saved_client;
      f.classList.toggle("found", !!(found || saved));
      $("#gcmFile").textContent = found ? `Found in Downloads: ${found}` : saved ? "Your Google client is saved. Click Connect."
        : "Ultron looks for the downloaded file in your Downloads folder.";
    },
    errors: { no_client: "NO CLIENT FILE IN DOWNLOADS · DO STEP 4, OR PASTE THE ID AND SECRET", bad_client: "THAT ISN'T A GOOGLE CLIENT ID AND SECRET",
      web_client: "THAT FILE IS A “WEB” CLIENT · CREATE A “DESKTOP APP” CLIENT", bad_file: "THE DOWNLOADED FILE IS DAMAGED · DOWNLOAD IT AGAIN",
      port_busy: "NO FREE PORT ON THIS PC · RESTART ULTRON", timeout: "NO ANSWER FROM THE BROWSER · TRY AGAIN", access_denied: "ACCESS NOT GRANTED",
      denied: "ACCESS NOT GRANTED", offline: "I CAN'T REACH GOOGLE · CHECK THE INTERNET", locked: "UNLOCK ULTRON FIRST",
      token: "GOOGLE REFUSED THE LOGIN · CHECK THE CLIENT ID AND SECRET" },
  });
  $("#chipPhone").addEventListener("click", phoneSetup.open);
  $("#calTag").addEventListener("click", calSetup.open);
  $("#tgmTest").addEventListener("click", async () => {
    const r = await api.phone_test();
    toast(r.ok ? "Test message sent, sir. · Message de test envoyé." : "Telegram didn't answer, sir.");
  });
  document.querySelectorAll("[data-link]").forEach((b) => b.addEventListener("click", () => api.open_link(b.dataset.link)));
  for (const id of ["#tgmToken", "#gcmId", "#gcmSecret"]) {
    $(id).addEventListener("keydown", (e) => {
      e.stopPropagation();
      if (e.key === "Enter") { e.preventDefault(); (id === "#tgmToken" ? phoneSetup : calSetup).go(); }
    });
  }
}

/* ------------------------------------------------------------------ events */
function bindUI() {
  bindSetups();
  bindSettings();
  bindAi();
  $("#bar").addEventListener("click", expand);
  $("#orb").addEventListener("click", () => { if (document.body.classList.contains("speaking")) stopSpeaking(); });
  $("#btnMin").addEventListener("click", collapse);
  $("#btnLock").addEventListener("click", async () => {
    if (!state.has_pin) return;
    await api.lock(); await tick();
  });
  $("#chatForm").addEventListener("submit", (e) => { e.preventDefault(); const i = $("#chatInput"); send(i.value); i.value = ""; });
  $("#btnMic").addEventListener("click", () => listen());
  $("#lockMic").addEventListener("click", () => listen());
  $("#chipVoice").addEventListener("click", openVoiceId);
  $("#chipSpotify").addEventListener("click", openSpotify);
  $("#npText").addEventListener("click", () => { if ($("#np").classList.contains("off")) openSpotify(); });
  document.querySelectorAll("[data-media]").forEach((b) => b.addEventListener("click", () => mediaButton(b.dataset.media)));
  $("#npMute").addEventListener("click", async () => { await api.volume_mute(!(state.volume || {}).muted); tick(); });
  $("#npVol").addEventListener("input", onVolume);
  $("#npVol").addEventListener("pointerdown", () => { volDragging = true; });
  document.addEventListener("pointerup", () => { volDragging = false; });
  $("#spmGo").addEventListener("click", spmGo);
  $("#spmCancel").addEventListener("click", closeSpotify);
  $("#spmForget").addEventListener("click", spmForget);
  $("#spmOpen").addEventListener("click", () => api.open_spotify_dashboard());
  $("#spmCopy").addEventListener("click", copyUri);
  $("#spmId").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); spmGo(); } e.stopPropagation(); });
  $("#vidGo").addEventListener("click", vidGo);
  $("#vidCancel").addEventListener("click", closeVoiceId);
  $("#vidForget").addEventListener("click", vidForget);
  $("#vidPin").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); vidGo(); } e.stopPropagation(); });
  $("#objForm").addEventListener("submit", async (e) => { e.preventDefault(); const i = $("#objInput"); if (i.value.trim()) { await api.add_objective(i.value); i.value = ""; tick(); } });
  $("#searches").addEventListener("click", (e) => {
    const src = e.target.closest("[data-src]");
    if (src) { e.stopPropagation(); api.open_source(src.dataset.src); return; }
    const item = e.target.closest("[data-sid]");
    if (!item) return;
    const id = Number(item.dataset.sid);
    if (openSearches.has(id)) openSearches.delete(id); else openSearches.add(id);
    item.classList.toggle("open");
  });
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
    if (document.body.classList.contains("vid-open")) { if (e.key === "Escape") closeVoiceId(); return; }
    if (document.body.classList.contains("spm-open")) { if (e.key === "Escape") closeSpotify(); return; }
    for (const m of [phoneSetup, calSetup]) if (m.isOpen()) { if (e.key === "Escape") m.close(); return; }
    if (document.body.classList.contains("setm-open")) { if (e.key === "Escape") closeSettings(); return; }
    if (document.body.classList.contains("aim-open")) { if (e.key === "Escape") closeAi(); return; }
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
    this.enrolled = p.get("enrolled") !== "0";
    this.searches = [
      { id: 2, text: "Qui a gagné le match du Raja hier ?", status: "done", ts: now - 4000, lang: "fr",
        answer: "Le Raja a battu le Wydad 2-1 dimanche soir au stade Mohammed V, monsieur, grâce à un but dans les dernières minutes.",
        sources: [{ source: "hespress.com", url: "https://www.hespress.com", title: "Raja 2-1 Wydad" }, { source: "le360.ma", url: "https://le360.ma", title: "Botola Pro" },
          { source: "MAP Express", url: "https://www.mapexpress.ma", title: "Derby" }] },
      { id: 1, text: "Price of RTX 5060 Morocco", status: "done", ts: now - 9000, lang: "en",
        answer: "The RTX 5060 sells for about 3,900 to 4,400 dirhams in Moroccan shops, sir.",
        sources: [{ source: "ultrapc.ma", url: "https://www.ultrapc.ma", title: "RTX 5060" }] },
    ];
    if (p.get("search") === "busy") this.searches.unshift({ id: 3, text: "Prix du bitcoin aujourd'hui", status: "reading", ts: now - 3, sources: [{}, {}, {}, {}, {}] });
    this.phone = p.get("phone") !== "0"; this.gcal = p.get("google") !== "0";
    const day0 = new Date(); day0.setHours(0, 0, 0, 0); const d0 = day0.getTime() / 1000;
    this.events = [
      { id: "g1", title: "Dentist · Agdal", start: d0 + 86400 + 15 * 3600, end: d0 + 86400 + 16 * 3600, all_day: false },
      { id: "g2", title: "Football with Karim", start: d0 + 3 * 86400 + 18 * 3600, end: d0 + 3 * 86400 + 20 * 3600, all_day: false },
      { id: "g3", title: "Mom's birthday", start: d0 + 19 * 86400, end: d0 + 20 * 86400, all_day: true },
    ];
    this.sp = p.get("spotify") !== "0"; this.playing = true; this.vol = 42; this.muted = false; this.pos = 74000; this.t0 = Date.now();
    this.msgs = [
      [1, "user", "Ultron, ouvre Spotify et mets ma playlist focus.", "voice", null, now - 360],
      [2, "ultron", "Bien sûr, monsieur. Spotify est ouvert, la playlist « Focus » est en lecture.", "typed", "launched Spotify · playlist Focus", now - 355],
      [3, "user", "Set a 25 minute timer and remind me to drink water.", "typed", null, now - 10],
      [4, "ultron", "Done, sir. Timer set for 25 minutes. I'll remind you to drink water at " + hhmm(now + 1490) + ".", "typed", "timer 25:00 · reminder", now - 9],
    ].map(([id, role, text, source, action, ts]) => ({ id, role, text, source, action, ts }));
    this.objs = [{ id: 1, text: "Morning workout", done: 1 }, { id: 2, text: "Read 30 pages", done: 1 }, { id: 3, text: "Finish chapter 4", done: 0 }, { id: 4, text: "Learn 20 new words", done: 0 }];
    this.timers = [{ id: 1, label: "25 minutes timer", total: 1500, end: now + 1491 }];
    this.rems = [{ id: 1, text: "Drink water", due: now + 1490 }, { id: 2, text: "Gym bag", due: now + 36000 }, { id: 3, text: "Call grandma", due: now + 2 * 86400 + 3600 }];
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
      searches: this.searches,
      activity: [{ text: "Opened Spotify", ts: now - 355 }, { text: "From your phone: remind me at 18:00…", ts: now - 2400 }, { text: "Unknown voice → ignored", ts: now - 6000 }, { text: "Started with Windows", ts: now - 9800 }],
      phone: { connected: this.phone, problem: null }, calendar: { connected: this.gcal, problem: null, events: this.gcal ? this.events : [] },
      brain: { status: "ready", model: "qwen2.5-3b-instruct-q4_k_m", source: this.aiKeys.chatgpt ? "chatgpt" : "local",
        next: this.aiKeys.chatgpt ? "chatgpt" : this.aiKeys.claude ? "claude" : "local" }, memory_count: 12,
      voice: { status: "ready", voices: { en: "en_GB-alan-medium", fr: "fr_FR-tom-medium" } },
      listen: { status: "ready", state: "idle", model: "small" },
      guard: { status: "ready", enrolled: this.enrolled, id_on: this.enrolled, kws: true, enrolling: false },
      lock_reason: this.locked ? (new URLSearchParams(location.search).get("reason") || "voice") : null,
      voice_unlock: this.locked && (new URLSearchParams(location.search).get("reason") || "voice") !== "strikes",
      strikes: 0, max_strikes: 3,
      system: { cpu: 41, ram_used: 5.6, ram_total: 7.9 }, speak: false,
      music: this.sp ? { connected: true, playing: this.playing, track: "Instant Crush", artist: "Daft Punk, Julian Casablancas", device: "LAPTOP-ULTRON",
        art: "", duration: 337000, progress: this.pos + (this.playing ? Date.now() - this.t0 : 0) } : { connected: false },
      volume: { level: this.vol, muted: this.muted },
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
  async expand() {} async collapse() {} async greeting() {
    if (new URLSearchParams(location.search).get("brief") !== "1") return { lang: "en", text: "Hello, sir." };
    const brief = "Good morning, sir. It's Tuesday, December 15. In Rabat it's 17 degrees, partly cloudy. Your calendar is clear for the rest of the day. 2 objectives are open, starting with Finish chapter 4.";
    this.msgs.push({ id: this.msgs.length + 1, role: "ultron", text: brief, source: "system", action: "briefing", ts: Date.now() / 1000 });
    return { lang: "en", text: "Good morning, sir.", brief };
  }
  async lock() { this.locked = true; } async unlock() { this.locked = false; return { ok: true }; } async set_pin() { this.hasPin = true; return { ok: true }; }
  async quick_timer(m) { this.timers.push({ id: Date.now(), label: `${m} min timer`, total: m * 60, end: Date.now() / 1000 + m * 60 }); }
  async cancel_timer(id) { this.timers = this.timers.filter((t) => t.id !== id); }
  async add_objective(text) { this.objs.push({ id: Date.now(), text, done: 0 }); }
  async toggle_objective(id) { const o = this.objs.find((x) => x.id === id); if (o) o.done = o.done ? 0 : 1; }
  async delete_objective(id) { this.objs = this.objs.filter((x) => x.id !== id); }
  async delete_reminder(id) { this.rems = this.rems.filter((x) => x.id !== id); }
  async voiceid_begin() {
    this.vdone = Array(7).fill(false);
    const P = ["Ultron", "Ultron", "Ultron", "Ultron, what's the weather in Rabat today?", "Ultron, mets un minuteur de dix minutes, s'il te plaît.",
      "I'd like to listen to some music while I work tonight.", "Bonjour, c'est moi. Tu reconnais ma voix maintenant ?"];
    return { ok: true, prompts: P.map((text, i) => ({ kind: i < 3 ? "wake" : i < 5 ? "cmd" : "other", text })) };
  }
  async voiceid_record(i) { this.vi = i; this.vt = Date.now(); this.vseq = (this.vseq || 0) + 1; return { ok: true, seq: this.vseq }; }
  async voiceid_status() {
    const t = Date.now() - this.vt;
    if (t < 1500) return { state: "recording", level: 0.3 + 0.4 * Math.abs(Math.sin(t / 120)), result: null, done: this.vdone };
    this.vdone[this.vi] = true;
    return { state: "idle", level: 0, result: { seq: this.vseq, index: this.vi, ok: true, reason: "ok" }, done: this.vdone };
  }
  async voiceid_finish() { this.enrolled = true; return { ok: true, threshold: 0.45, consistency: 0.72, kws_hits: 4, kws_total: 5 }; }
  async voiceid_cancel() {} async voiceid_forget() { this.enrolled = false; return { ok: true }; }
  async media_button(cmd) {
    if (cmd === "toggle") { this.pos += this.playing ? Date.now() - this.t0 : 0; this.t0 = Date.now(); this.playing = !this.playing; }
    if (cmd === "next" || cmd === "prev") { this.pos = 0; this.t0 = Date.now(); }
    return { ok: true };
  }
  async volume_set(v) { this.vol = v; this.muted = false; return { ok: true, level: v }; }
  async volume_mute(on) { this.muted = on; return { ok: true }; }
  async spotify_status() { return { connected: this.sp, redirect_uri: "http://127.0.0.1:8765/callback" }; }
  async spotify_connect(id) {
    if (!/^[0-9a-f]{32}$/i.test(id)) return { ok: false, error: "bad_client_id" };
    this.spAt = Date.now(); return { ok: true };
  }
  async spotify_connect_status() {
    if (Date.now() - this.spAt < 2500) return { stage: "waiting" };
    this.sp = true; return { stage: "done", connected: true };
  }
  async open_source() {} async open_link() {}
  async phone_status() { return { connected: this.phone, bot: "UltronHomeBot" }; }
  get aiKeys() { return this._ai || (this._ai = { chatgpt: false, claude: false }); }
  async ai_status() {
    const k = this.aiKeys, next = k.chatgpt ? "chatgpt" : k.claude ? "claude" : "local";
    const one = (id, label, model, t) => ({ id, label, model, has_key: k[id], state: k[id] ? "ready" : "no_key", detail: "",
      retry_in: 0, tokens_month: k[id] ? t : 0, monthly_limit: 0 });
    return { order: [one("chatgpt", "ChatGPT", "chat-latest", 48200), one("claude", "Claude", "claude-opus-5-5", 9100),
      { id: "local", label: "This PC", state: "ready", model: "qwen2.5-3b-instruct-q4_k_m" }], source: next, next };
  }
  async ai_set_key(id, key) {
    if (key && key.length < 20) return { ok: false, error: "bad_key" };
    this.aiKeys[id] = !!key;
    return { ok: true, ai: await this.ai_status() };
  }
  async ai_test(id) { return this.aiKeys[id] ? { ok: true, text: "Ready, sir.", ai: await this.ai_status() } : { ok: false, error: "no_key" }; }
  async phone_connect(tok) {
    if (!/^\d{5,12}:[\w-]{30,50}$/.test(tok)) return { ok: false, error: "bad_token" };
    this.phAt = Date.now(); return { ok: true, code: "482913", bot: "UltronHomeBot", link: "https://t.me/UltronHomeBot?start=482913" };
  }
  async phone_pair_status() { if (Date.now() - this.phAt < 4000) return { stage: "waiting" }; this.phone = true; return { stage: "done", connected: true }; }
  async phone_cancel() {} async phone_disconnect() { this.phone = false; return { ok: true }; } async phone_test() { return { ok: true }; }
  async calendar_status() { return { connected: this.gcal, download: "client_secret_7240-ultron.apps.googleusercontent.com.json", saved_client: false }; }
  async calendar_connect() { this.gcAt = Date.now(); return { ok: true }; }
  async calendar_connect_status() { if (Date.now() - this.gcAt < 2500) return { stage: "waiting" }; this.gcal = true; return { stage: "done", connected: true }; }
  async calendar_cancel() {} async calendar_disconnect() { this.gcal = false; return { ok: true }; }
  async settings_get() {
    this.prefs = this.prefs || { speak: true, sounds: true, briefing: true, phone_briefing: true, brief_time: "07:30", lock_on_start: false, autostart: true };
    return { ...this.prefs, autostart_available: true, has_pin: this.hasPin, phone: this.phone };
  }
  async settings_set(k, v) {
    await this.settings_get();
    if (k === "phone_briefing" && v && !this.phone) return { ok: false, error: "no_phone", settings: await this.settings_get() };
    this.prefs[k] = v; return { ok: true, settings: await this.settings_get() };
  }
  async open_data_folder() {}
  async spotify_cancel() {} async spotify_disconnect() { this.sp = false; return { ok: true }; } async open_spotify_dashboard() {}
}

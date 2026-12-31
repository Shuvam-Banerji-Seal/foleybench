// The dial: draws the curve, plays the music, and lets both be changed.
(() => {
  const RATE = 48000, Q = 1.4, REACH = 15, LOW = 22.3, HIGH = 22627; // half an octave around the first and last slider
  const PITCH = [31.5, 63, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
  const PRESETS = [
    ["Flat", [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]],
    ["Bass up", [6, 5.5, 4, 1, -.5, 0, 0, 0, 0, 0]],
    ["Clear voices", [-6, -4, -2, -1, .5, 2, 3.5, 3, .5, -1]],
    ["Small speakers", [-12, -8, 1, 3, 1, 0, 0, 1, 2, 1.5]],
    ["Music", [3.5, 3, 1.5, 0, -1, -.5, .5, 1.5, 2.5, 3]],
    ["Soft", [1, 1, .5, 0, 0, -.5, -2, -3, -3.5, -4]],
  ];
  const $ = (id) => document.getElementById(id);
  const canvas = $("dial"), g = canvas.getContext("2d");
  const gains = PRESETS[1][1].slice();
  let without = false, held = -1, sound = null, frame = 0;

  const short = (hz) => (hz >= 1000 ? `${+(hz / 1000).toFixed(1)}k` : `${Math.round(hz)}`);
  const signed = (db) => (Math.abs(db) < .05 ? "0" : `${db > 0 ? "+" : "−"}${Math.abs(db).toFixed(1)}`);

  // What low volume takes away, and two filters that give it back.
  const quiet = () => {
    const a = $("fuller").checked ? Math.min(30, -$("volume").value) : 0;
    return [["lowshelf", 85, .33 * a], ["lowshelf", 260, .2 * a], ["highshelf", 9800, .12 * a]];
  };
  // The same formulas as in the browser's own filters, so the picture is what you hear.
  const level = (type, f0, db, hz) => {
    if (!db) return 0;
    const A = 10 ** (db / 40), w = 2 * Math.PI * f0 / RATE, c = Math.cos(w), s = Math.sin(w);
    let b, a;
    if (type === "peaking") {
      const al = s / (2 * Q);
      b = [1 + al * A, -2 * c, 1 - al * A]; a = [1 + al / A, -2 * c, 1 - al / A];
    } else {
      const k = 2 * Math.sqrt(A) * s / Math.SQRT2, m = type === "lowshelf" ? 1 : -1;
      b = [A * (A + 1 - m * (A - 1) * c + k), 2 * m * A * (A - 1 - m * (A + 1) * c), A * (A + 1 - m * (A - 1) * c - k)];
      a = [A + 1 + m * (A - 1) * c + k, -2 * m * (A - 1 + m * (A + 1) * c), A + 1 + m * (A - 1) * c - k];
    }
    const z = 2 * Math.PI * hz / RATE, c1 = Math.cos(z), s1 = Math.sin(z), c2 = Math.cos(2 * z), s2 = Math.sin(2 * z);
    const size = (p) => (p[0] + p[1] * c1 + p[2] * c2) ** 2 + (p[1] * s1 + p[2] * s2) ** 2;
    return 10 * Math.log10(size(b) / size(a));
  };
  const curve = (hz) => PITCH.reduce((d, f, i) => d + level("peaking", f, gains[i], hz), 0);
  const added = (hz) => quiet().reduce((d, [t, f, db]) => d + level(t, f, db, hz), 0);

  // ---- Drawing
  let W = 0, H = 0;
  const box = () => ({ l: 0, r: W, t: 46, b: H - 14 });
  const X = (hz) => { const b = box(); return b.l + Math.log(hz / LOW) / Math.log(HIGH / LOW) * (b.r - b.l); };
  const HZ = (x) => { const b = box(); return LOW * (HIGH / LOW) ** ((x - b.l) / (b.r - b.l)); };
  const Y = (db) => { const b = box(); return (b.t + b.b) / 2 - db / REACH * (b.b - b.t) / 2; };
  const DB = (y) => { const b = box(); return ((b.t + b.b) / 2 - y) / ((b.b - b.t) / 2) * REACH; };

  function draw() {
    const r = canvas.getBoundingClientRect(), d = Math.min(devicePixelRatio || 1, 2);
    if (canvas.width !== Math.round(r.width * d) || canvas.height !== Math.round(r.height * d)) {
      canvas.width = Math.round(r.width * d); canvas.height = Math.round(r.height * d);
    }
    W = r.width; H = r.height;
    g.setTransform(d, 0, 0, d, 0, 0);
    g.clearRect(0, 0, W, H);
    const b = box();
    // The lamp behind the glass.
    const lamp = g.createRadialGradient(W / 2, 0, 0, W / 2, 0, W * .62);
    lamp.addColorStop(0, "#1b75ac88"); lamp.addColorStop(1, "#1b75ac00");
    g.fillStyle = lamp; g.fillRect(0, 0, W, H);

    // The scale, long lines for the numbers as on a tuner.
    g.strokeStyle = "#cbeaff"; g.fillStyle = "#cbeaff"; g.lineWidth = 1;
    g.font = `600 ${W < 560 ? 11 : 15}px Archivo, sans-serif`; g.fontStretch = "expanded"; g.textAlign = "center"; g.textBaseline = "middle";
    for (let p = 1; p <= 4; p++) for (let k = 1; k < 10; k++) for (const h of p > 1 && k < 3 ? [k, k + .5] : [k]) {
      const hz = h * 10 ** p;
      if (hz < 25 || hz > 20000) continue;
      const main = h === 1 || h === 2 || h === 5, x = Math.round(X(hz)) + .5;
      g.globalAlpha = main ? .95 : .5;
      g.beginPath(); g.moveTo(x, main ? 28 : 33); g.lineTo(x, 42); g.stroke();
      if (main) {
        if (x < W - 20) g.fillText(short(hz), x, 16);
        g.globalAlpha = .13; g.beginPath(); g.moveTo(x, b.t); g.lineTo(x, H); g.stroke();
      }
    }
    g.globalAlpha = .6; g.beginPath(); g.moveTo(0, 42.5); g.lineTo(W, 42.5); g.stroke();
    g.textAlign = "left"; g.font = "500 11px Archivo, sans-serif";
    for (const db of [-12, -6, 0, 6, 12]) {
      const y = Math.round(Y(db)) + .5;
      g.globalAlpha = db ? .16 : .45; g.beginPath(); g.moveTo(0, y); g.lineTo(W, y); g.stroke();
      g.globalAlpha = .75; g.fillText(db ? signed(db).replace(".0", "") : "0", 8, y - 8);
    }
    g.globalAlpha = 1;

    // What is playing.
    if (sound?.on) {
      const a = sound.look, n = 72, w = W / n;
      a.getFloatFrequencyData(sound.data);
      g.fillStyle = "#58b8f0";
      for (let i = 0; i < n; i++) {
        const lo = HZ(i * w), hi = HZ((i + 1) * w), k = sound.ctx.sampleRate / a.fftSize;
        let top = -120;
        for (let j = Math.floor(lo / k); j <= Math.max(Math.floor(lo / k), Math.ceil(hi / k) - 1) && j < sound.data.length; j++) top = Math.max(top, sound.data[j]);
        // Pitches get wider upwards, so music falls. This evens the picture.
        const v = Math.max(0, Math.min(1, (top + 88 + Math.log2(lo / 100) * 2.2) / 72));
        sound.bars[i] = Math.max(v, (sound.bars[i] || 0) - .018);
        g.globalAlpha = .1 + .3 * sound.bars[i];
        g.fillRect(i * w + 1, H - sound.bars[i] * (H - b.t), w - 2, H);
      }
      g.globalAlpha = 1;
    }

    // The curve: a glowing line, and what low volume adds on top.
    const path = (f) => { g.beginPath(); for (let x = 0; x <= W; x += 3) g.lineTo(x, Y(Math.max(-22, Math.min(22, f(HZ(x)))))); };
    const extra = quiet()[0][2] > 0 && !without;
    if (extra) {
      path((hz) => curve(hz) + added(hz)); g.strokeStyle = "#ffd9c9"; g.lineWidth = 1.5; g.setLineDash([2, 5]); g.lineCap = "round"; g.stroke(); g.setLineDash([]);
    }
    path(without ? () => 0 : curve);
    g.strokeStyle = "#ff6a45"; g.lineJoin = "round"; g.lineWidth = 3.5; g.shadowColor = "#ff6a45"; g.shadowBlur = 14; g.stroke(); g.shadowBlur = 0;
    if (!without) for (let i = 0; i < 10; i++) {
      g.beginPath(); g.arc(X(PITCH[i]), Y(gains[i]), i === held ? 8 : 5.5, 0, 7); g.fillStyle = i === held ? "#ff6a45" : "#062a45"; g.fill(); g.lineWidth = 2; g.stroke();
    }
    frame = 0;
    if (sound?.on) ask();
  }
  const ask = () => { frame ||= requestAnimationFrame(draw); };

  // ---- Sliders and presets
  const faders = PITCH.map((hz, i) => {
    const box = document.createElement("label"), out = document.createElement("output"), bar = document.createElement("input"), name = document.createElement("b");
    box.className = "fader"; bar.type = "range"; bar.min = -12; bar.max = 12; bar.step = .5; bar.setAttribute("aria-label", `${short(hz)} hertz`.replace("k ", " kilo"));
    name.textContent = short(hz); name.setAttribute("aria-hidden", "true"); box.append(out, bar, name); $("faders").append(box);
    bar.addEventListener("input", () => { gains[i] = +bar.value; changed(); });
    bar.addEventListener("dblclick", () => { gains[i] = 0; changed(); });
    return { bar, out };
  });
  const keys = PRESETS.map(([name, list]) => {
    const b = document.createElement("button");
    b.type = "button"; b.textContent = name; $("keys").append(b);
    b.addEventListener("click", () => glide(list));
    return b;
  });
  let gliding = 0;
  function glide(list) {
    cancelAnimationFrame(gliding);
    const from = gains.slice(), begun = performance.now(), time = matchMedia("(prefers-reduced-motion: reduce)").matches ? 1 : 260;
    const step = (now) => {
      const t = Math.min(1, Math.max(0, (now - begun) / time)), e = 1 - (1 - t) ** 3;
      for (let i = 0; i < 10; i++) gains[i] = from[i] + (list[i] - from[i]) * e;
      changed();
      if (t < 1) gliding = requestAnimationFrame(step);
    };
    gliding = requestAnimationFrame(step);
  }
  function changed() {
    faders.forEach((f, i) => { f.bar.value = gains[i]; f.out.textContent = signed(gains[i]); f.bar.setAttribute("aria-valuetext", `${signed(gains[i])} decibels`); });
    keys.forEach((k, i) => k.setAttribute("aria-pressed", PRESETS[i][1].every((v, j) => Math.abs(v - gains[j]) < .26)));
    tune(); ask();
  }

  // ---- Dragging on the dial
  const at = (e) => { const r = canvas.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
  canvas.addEventListener("pointerdown", (e) => {
    const [x] = at(e);
    held = PITCH.reduce((b, hz, i) => (Math.abs(X(hz) - x) < Math.abs(X(PITCH[b]) - x) ? i : b), 0);
    cancelAnimationFrame(gliding); canvas.setPointerCapture(e.pointerId); move(e);
  });
  const move = (e) => {
    if (held < 0) return;
    const db = Math.max(-12, Math.min(12, DB(at(e)[1])));
    gains[held] = Math.abs(db) < .4 ? 0 : Math.round(db * 2) / 2;
    changed();
  };
  canvas.addEventListener("pointermove", move);
  for (const n of ["pointerup", "pointercancel"]) canvas.addEventListener(n, () => { held = -1; ask(); });

  // ---- Sound
  async function start() {
    const ctx = new (window.AudioContext || window.webkitAudioContext)();
    const file = await fetch("song.m4a").then((r) => { if (!r.ok) throw new Error(r.status); return r.arrayBuffer(); });
    const music = await ctx.decodeAudioData(file);
    const bands = PITCH.map((hz) => new BiquadFilterNode(ctx, { type: "peaking", frequency: hz, Q, gain: 0 }));
    const low = quiet().map(([type, frequency]) => new BiquadFilterNode(ctx, { type, frequency, gain: 0 }));
    const room = new GainNode(ctx), out = new GainNode(ctx, { gain: 0 }), look = new AnalyserNode(ctx, { fftSize: 8192, smoothingTimeConstant: .55 });
    const play = new AudioBufferSourceNode(ctx, { buffer: music, loop: true, loopStart: .2, loopEnd: 20.2 });
    [play, ...bands, ...low, room, look, out, ctx.destination].reduce((a, b) => (a.connect(b), b));
    play.start(0, .2);
    sound = { ctx, bands, low, room, look, out, data: new Float32Array(look.frequencyBinCount), bars: [], on: false };
  }
  // Power of the music in every octave, and how much each counts for ears.
  const MUSIC = [-12.7, -2.9, -6.4, -11.6, -12.9, -14.5, -19.2, -20.6, -19.4, -19.7], EARS = [-7, -2.2, -.7, -.2, 0, .3, 2.6, 3.6, 4, 4];
  const match = () => {
    let top = 0, plain = 0, shaped = 0;
    for (let hz = 25; hz < 20000; hz *= 1.09) top = Math.max(top, curve(hz) + added(hz));
    PITCH.forEach((hz, i) => {
      const p = 10 ** ((MUSIC[i] + EARS[i]) / 10);
      plain += p; shaped += p * 10 ** ((curve(hz) + added(hz) - top) / 10);
    });
    return 10 * Math.log10(shaped / plain);
  };
  function tune() {
    if (!sound) return;
    const t = sound.ctx.currentTime, to = (p, v) => p.setTargetAtTime(v, t, .02);
    sound.bands.forEach((b, i) => to(b.gain, without ? 0 : gains[i]));
    quiet().forEach(([, , db], i) => to(sound.low[i].gain, without ? 0 : db));
    // Boosts make room for themselves, as in the app.
    let top = 0;
    if (!without) for (let hz = 25; hz < 20000; hz *= 1.09) top = Math.max(top, curve(hz) + added(hz));
    // Without the equaliser, it plays just as loud as with it. Otherwise the
    // louder one would always seem better.
    to(sound.room.gain, 10 ** ((without ? match() : -top) / 20));
    to(sound.out.gain, sound.on ? 10 ** ($("volume").value / 20) : 0);
  }
  $("play").addEventListener("click", async () => {
    const b = $("play"), text = b.querySelector("b");
    try {
      if (!sound) { b.disabled = true; text.textContent = "Loading"; await start(); }
      sound.on = !sound.on;
      if (sound.on) await sound.ctx.resume();
      tune();
      if (!sound.on) setTimeout(() => sound.on || sound.ctx.suspend(), 150);
      text.textContent = sound.on ? "Stop" : "Play music";
      b.setAttribute("aria-pressed", sound.on);
    } catch {
      text.textContent = "Could not load";
    }
    b.disabled = false; ask();
  });
  const hold = $("without"), off = (v) => { if (without !== v) { without = v; hold.classList.toggle("down", v); tune(); ask(); } };
  hold.addEventListener("pointerdown", (e) => { hold.setPointerCapture(e.pointerId); off(true); });
  for (const n of ["pointerup", "pointercancel", "blur"]) hold.addEventListener(n, () => off(false));
  hold.addEventListener("keydown", (e) => { if (e.key === " " || e.key === "Enter") { e.preventDefault(); off(true); } });
  hold.addEventListener("keyup", () => off(false));
  for (const id of ["volume", "fuller"]) $(id).addEventListener("input", () => { tune(); ask(); });
  $("volume").addEventListener("input", (e) => e.target.setAttribute("aria-valuetext", `${e.target.value} decibels`));

  new ResizeObserver(ask).observe(canvas);
  document.fonts?.ready.then(ask);
  changed();
})();

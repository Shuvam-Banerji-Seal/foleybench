"use strict";
(() => {
  const D = window.DATA;
  const LANES = [["music", "Music"], ["movement", "Movement"], ["hits", "Hits"], ["interface", "Pops and chime"]];
  // Seconds at which something lands in the film.
  const HITS = [2.4, 3.6, 3.9, 4.2, 4.5, 4.8, 7.0, 9.75, 11.0];
  const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const $ = (id) => document.getElementById(id);
  const film = $("film"), stage = document.querySelector(".stage"), play = $("play"), strips = $("strips");

  function wave(canvas, peaks, color) {
    const k = Math.min(2, devicePixelRatio || 1), w = canvas.clientWidth, h = canvas.clientHeight;
    if (!w || !h) return;
    canvas.width = w * k; canvas.height = h * k;
    const c = canvas.getContext("2d");
    c.scale(k, k); c.fillStyle = color;
    const n = Math.floor(w / 3), mid = h / 2;
    for (let i = 0; i < n; i++) {
      const a = Math.floor(i * peaks.length / n), b = Math.max(a + 1, Math.floor((i + 1) * peaks.length / n));
      let p = 0;
      for (let j = a; j < b; j++) p = Math.max(p, peaks[j] || 0);
      const y = Math.max(1, Math.pow(p / 99, 0.8) * (h - 4));
      c.fillRect(i * 3, mid - y / 2, 2, y);
    }
  }

  // ---- The film and its strips ----
  let audio, tracks = {}, began = 0, playing = false, loading = null;
  const on = Object.fromEntries(LANES.map(([k]) => [k, true]));
  for (const [key, name] of LANES) {
    const b = document.createElement("button");
    b.type = "button"; b.className = "strip"; b.setAttribute("aria-pressed", "true");
    b.innerHTML = `<canvas></canvas><b>${name}</b>`;
    b.addEventListener("click", () => {
      on[key] = !on[key];
      b.setAttribute("aria-pressed", on[key]);
      if (tracks[key]) tracks[key].gain.gain.setTargetAtTime(on[key] ? 1 : 0, audio.currentTime, 0.015);
    });
    strips.append(b);
  }
  const line = document.createElement("div");
  line.className = "head-line";
  strips.append(line);

  const context = () => (audio ||= new (window.AudioContext || window.webkitAudioContext)());
  const get = async (url) => context().decodeAudioData(await (await fetch(url)).arrayBuffer());

  async function load() {
    loading ||= Promise.all(LANES.map(async ([k]) => { tracks[k] = { data: await get(`audio/${k}.m4a`) }; }));
    return loading;
  }
  function stopTracks() {
    for (const t of Object.values(tracks)) if (t.node) { t.node.onended = null; t.node.stop(); t.node = null; }
  }
  async function start(at = 0) {
    await load();
    await audio.resume();
    stopTracks();
    film.loop = false; film.currentTime = at;
    const when = audio.currentTime + 0.08;
    for (const [k, t] of Object.entries(tracks)) {
      t.gain = audio.createGain(); t.gain.gain.value = on[k] ? 1 : 0;
      t.node = audio.createBufferSource(); t.node.buffer = t.data;
      t.node.connect(t.gain).connect(audio.destination);
      t.node.start(when, at);
    }
    began = when - at; playing = true;
    setTimeout(() => film.play(), 80);
    stage.classList.add("playing"); play.textContent = "Stop";
  }
  function stop() {
    playing = false; stopTracks(); film.pause();
    stage.classList.remove("playing"); play.textContent = "Play it with sound";
  }
  play.addEventListener("click", async () => {
    if (playing) return stop();
    play.textContent = "Loading the sound…";
    try { await start(0); } catch { play.textContent = "The sound could not be loaded. Try again"; loading = null; }
  });

  // ---- Streamers and punches ----
  const cues = $("cues"), show = $("streamers");
  function drawCues(t) {
    const w = cues.clientWidth, h = cues.clientHeight, k = Math.min(2, devicePixelRatio || 1);
    if (cues.width !== Math.round(w * k)) { cues.width = Math.round(w * k); cues.height = Math.round(h * k); }
    const c = cues.getContext("2d");
    c.setTransform(k, 0, 0, k, 0, 0); c.clearRect(0, 0, w, h);
    if (!show.checked) return;
    for (const at of HITS) {
      const lead = at > 3.5 && at < 5 ? 0.28 : 0.8;
      const x = (t - (at - lead)) / lead;
      if (x > 0 && x < 1) {
        // The line leans, and stands at the right edge when the hit comes.
        c.strokeStyle = "#fff"; c.lineWidth = Math.max(3, w / 190); c.beginPath();
        c.moveTo(x * w, 0); c.lineTo(x * w - w * 0.05, h); c.stroke();
      }
      if (t >= at && t < at + 0.09) {
        c.fillStyle = "#fff"; c.beginPath(); c.arc(w - h * 0.14, h * 0.14, h * 0.075, 0, 7); c.fill();
      }
    }
  }
  function tick() {
    let t = film.currentTime;
    if (playing) {
      const heard = audio.currentTime - began - (audio.outputLatency || 0);
      if (heard >= D.secs) stop();
      // The sound leads and the picture follows, as in the app.
      else if (Math.abs(film.currentTime - heard) > 0.07 && !film.seeking) film.currentTime = Math.max(0, heard);
      t = Math.max(0, heard);
    }
    line.style.transform = `translateX(${Math.min(1, t / D.secs) * strips.clientWidth}px)`;
    drawCues(t);
    requestAnimationFrame(tick);
  }

  // ---- The made sounds ----
  const pads = $("pads"), cache = {};
  let ringing = null;
  for (const s of D.sounds) {
    const b = document.createElement("button");
    b.type = "button"; b.className = "pad"; b.setAttribute("aria-label", `Play ${s.name}, ${s.secs} seconds`);
    // Every doubling in length adds the same width.
    b.style.minWidth = `${Math.round(84 + 26 * Math.log2(1 + s.secs * 9))}px`;
    b.style.flexGrow = Math.max(0.4, Math.log2(1 + s.secs * 4)).toFixed(2);
    b.innerHTML = `<canvas></canvas><b>${s.name}</b><i></i>`;
    b.addEventListener("click", async () => {
      if (playing) stop();
      if (ringing) { ringing.stop(); ringing = null; }
      cache[s.file] ||= get(`audio/${s.file}`);
      const data = await cache[s.file];
      await audio.resume();
      const node = audio.createBufferSource();
      node.buffer = data; node.connect(audio.destination); node.start(); ringing = node;
      b.classList.add("on");
      const mark = b.querySelector("i");
      const run = mark.animate([{ transform: "none", opacity: 1 }, { transform: `translateX(${b.clientWidth}px)`, opacity: 1 }], { duration: data.duration * 1000 });
      node.onended = () => { b.classList.remove("on"); run.cancel(); if (ringing === node) ringing = null; };
    });
    pads.append(b);
  }

  const frames = $("frames");
  for (let i = 0; i <= 8; i++) {
    const l = document.createElementNS("http://www.w3.org/2000/svg", "line");
    const x = i * 1000 / 30 * 3.6;
    if (x > 1000) break;
    for (const [k, v] of Object.entries({ x1: x, x2: x, y1: 40, y2: 286 })) l.setAttribute(k, v);
    frames.append(l);
  }

  function draw() {
    strips.querySelectorAll(".strip canvas").forEach((c, i) => wave(c, D.lanes[LANES[i][0]], "#f0c9ae"));
    pads.querySelectorAll(".pad canvas").forEach((c, i) => wave(c, D.sounds[i].p, "#f0c9ae"));
  }
  draw();
  let later;
  addEventListener("resize", () => { clearTimeout(later); later = setTimeout(draw, 120); });
  if (!calm) film.play().catch(() => {});
  tick();
})();

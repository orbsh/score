// The page's whole job: fetch the two files, copy them into wasm memory, draw the
// buffer the lib hands back, and forward keys. Every rule — layout, selection,
// filters, what a key means — is in Rust (ADR-0002 §1, §不做 "不把布局写进 JS").
//
//     deck.html?graph=ring.scg&journal=run.jrn
//
// The two files are the program and the log, in the same shapes `score compile` and
// `score run --journal` write: nothing is parsed here, the wasm decode is the only
// reader.

const params = new URLSearchParams(location.search);
const graphURL = params.get("graph") || "ring.scg";
const journalURL = params.get("journal") || "run.jrn";

const canvas = document.getElementById("c");
const ctx = canvas.getContext("2d");
const what = document.getElementById("what");

let ex = null;
/** wasm memory grows, so every access makes a fresh view. */
const mem = () => new Uint8Array(ex.memory.buffer);

const CODE = { Backspace: 8, Tab: 9, Enter: 13, Escape: 27 };

async function start() {
  const [graph, journal, wasm] = await Promise.all([
    fetch(graphURL).then((r) => r.arrayBuffer()),
    fetch(journalURL)
      .then((r) => (r.ok ? r.arrayBuffer() : new ArrayBuffer(0)))
      .catch(() => new ArrayBuffer(0)),
    fetch("score_deck_wasm.wasm").then((r) => r.arrayBuffer()),
  ]);
  const { instance } = await WebAssembly.instantiate(wasm, {});
  ex = instance.exports;

  const at = ex.deck_in(graph.byteLength + journal.byteLength);
  mem().set(new Uint8Array(graph), at);
  mem().set(new Uint8Array(journal), at + graph.byteLength);
  if (ex.deck_open(graph.byteLength, journal.byteLength) !== 0) {
    const why = new TextDecoder().decode(
      mem().slice(ex.deck_why(), ex.deck_why() + ex.deck_why_len()),
    );
    what.textContent = why;
    document.title = "deck failed: " + why;
    throw new Error(why);
  }

  window.addEventListener("keydown", onKey);
  /** The same path a real key takes, for a probe with no keyboard. */
  window.__press = (code) => {
    const changed = ex.deck_press(code);
    if (changed) draw();
    return changed;
  };
  draw();
  what.textContent = graphURL;
  document.title = "deck ok: " + window.__commands;
}

// One command, in the layout `score_deck::host_canvas` writes:
//   0 rect x y w h rgba [0|1 rgba width]
//   1 round x y w h radius rgba [0|1 rgba width]
//   2 line ax ay bx by rgba width
//   3 arc cx cy r from to rgba width
//   4 text x y size align rgba u32len utf8
function draw() {
  const at = ex.deck_render();
  const bytes = mem().slice(at, at + ex.deck_len());
  const dv = new DataView(bytes.buffer);
  const f = (o) => dv.getFloat32(o, true);
  const u8 = (o) => bytes[o];
  const u32 = (o) => dv.getUint32(o, true);
  const rgba = (o) => `rgba(${bytes[o]},${bytes[o + 1]},${bytes[o + 2]},${bytes[o + 3] / 255})`;
  const stroke = (o) => [u8(o) === 1, u8(o) === 1 ? rgba(o + 1) : null, u8(o) === 1 ? f(o + 5) : 0];

  canvas.width = Math.max(320, Math.ceil(f(0)));
  canvas.height = Math.max(240, Math.ceil(f(4)));
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.fillStyle = "#f4f1ec";
  ctx.fillRect(0, 0, canvas.width, canvas.height);

  let o = 8;
  let n = 0;
  const texts = [];
  while (o < bytes.length) {
    const kind = u8(o++);
    if (kind === 0 || kind === 1) {
      const x = f(o), y = f(o + 4), w = f(o + 8), h = f(o + 12);
      o += 16;
      let radius = 0;
      if (kind === 1) { radius = f(o); o += 4; }
      const fill = rgba(o);
      o += 4;
      const [has, ink, width] = stroke(o);
      o += 1 + (has ? 8 : 0);
      ctx.beginPath();
      if (radius > 0 && ctx.roundRect) ctx.roundRect(x, y, w, h, radius);
      else ctx.rect(x, y, w, h);
      ctx.fillStyle = fill;
      ctx.fill();
      if (has) { ctx.strokeStyle = ink; ctx.lineWidth = width; ctx.stroke(); }
    } else if (kind === 2) {
      const ax = f(o), ay = f(o + 4), bx = f(o + 8), by = f(o + 12);
      o += 16;
      const ink = rgba(o);
      o += 4;
      const width = f(o);
      o += 4;
      ctx.beginPath();
      ctx.moveTo(ax, ay);
      ctx.lineTo(bx, by);
      ctx.strokeStyle = ink;
      ctx.lineWidth = width;
      ctx.stroke();
    } else if (kind === 3) {
      const cx = f(o), cy = f(o + 4), r = f(o + 8), from = f(o + 12), to = f(o + 16);
      o += 20;
      const ink = rgba(o);
      o += 4;
      const width = f(o);
      o += 4;
      ctx.beginPath();
      ctx.arc(cx, cy, r, from * 2 * Math.PI, to * 2 * Math.PI);
      ctx.strokeStyle = ink;
      ctx.lineWidth = width;
      ctx.stroke();
    } else if (kind === 4) {
      const x = f(o), y = f(o + 4), size = f(o + 8);
      o += 12;
      const align = u8(o++);
      const ink = rgba(o);
      o += 4;
      const len = u32(o);
      o += 4;
      const text = new TextDecoder().decode(bytes.slice(o, o + len));
      o += len;
      texts.push(text);
      ctx.font = `${size}px ui-sans-serif, system-ui, sans-serif`;
      ctx.fillStyle = ink;
      ctx.textAlign = ["left", "center", "right"][align] || "left";
      ctx.textBaseline = "middle";
      ctx.fillText(text, x, y);
    } else {
      throw new Error("no command " + kind + " at " + o);
    }
    n += 1;
  }
  window.__commands = n;
  window.__texts = texts;
  // A probe's eye: how much of the canvas is not paper. Off by default, because
  // reading a megapixel back every frame is not a thing a viewer should do.
  if (params.has("ink")) {
    const img = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
    let ink = 0;
    for (let i = 0; i < img.length; i += 4) {
      if (img[i] !== 0xf4 || img[i + 1] !== 0xf1 || img[i + 2] !== 0xec) ink += 1;
    }
    window.__ink = ink;
  }
}

function onKey(e) {
  let code = null;
  if (e.ctrlKey && (e.key === "z" || e.key === "Z")) code = 26;
  else if (CODE[e.key] !== undefined) code = CODE[e.key];
  else if (e.key === "ArrowLeft") code = 37;
  else if (e.key === "ArrowRight") code = 39;
  else if ([...e.key].length === 1) code = e.key.codePointAt(0);
  if (code === null) return;
  e.preventDefault();
  // `l` cycles the layout: a call by name, because a layout is a host's switch and
  // the deck has no key for it (ADR-0002 §3.1).
  if (code === 108) { ex.deck_cycle_layout(); draw(); return; }
  if (ex.deck_press(code)) draw();
}

start().catch((e) => {
  console.error(e);
  document.title = "deck failed: " + e.message;
});
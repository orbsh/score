// The page's whole job: fetch the two files, copy them into wasm memory, draw the
// buffer the lib hands back, and forward keys. Every rule — layout, selection,
// filters, what a key means — is in Rust (ADR-0002 §1, §不做 "不把布局写进 JS").
//
//     deck.html?graph=ring.scg&journal=run.jrn
//     deck.html?graph=ring.scg&journal=run.jrn&follow=1&poll=250
//
// With `follow`, the journal is fetched on a timer and read from where the last poll
// stopped (`journal::Tail`): only the bytes that arrived are parsed, and only the firings
// that are new are appended (`Deck::extend`) — the same rule the window uses when a run
// hands it entries, so a reader who scrubbed back is not dragged to the end. A file that
// was compacted under the reader is shorter than what was read: that is `Deck::replaced`,
// the log is swapped, and the camera stays where it was.
//
// The two files are the program and the log, in the same shapes `score compile` and
// `score run --journal` write: nothing is parsed here, the wasm decode is the only
// reader.

const params = new URLSearchParams(location.search);
const graphURL = params.get("graph") || "ring.scg";
const journalURL = params.get("journal") || "run.jrn";
const follow = params.has("follow");
const poll = Number(params.get("poll") || 250);
/// `?try=wheel|search|fit`: a scripted interaction, for a probe with no hands. The page
/// dispatches the same events a person would and then says what the picture did, so a
/// headless run can read it from the title without a debugging socket.
const attempt = params.get("try");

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
  // The window is the frame: tell wasm how big it is, and again whenever it changes.
  // 1:1 is the ceiling (score ADR-0002 §7.6), so a small page is centred and a large
  // one is shown shrunk — readable as an outline before you zoom into it.
  const fit = () => {
    ex.deck_fit(window.innerWidth, window.innerHeight);
    draw();
  };
  window.addEventListener("resize", fit);
  window.__fit = fit;
  /** The same path the wheel takes, for a probe with no pointer. */
  window.__zoom = (factor, x, y) => {
    if (ex.deck_zoom_at(factor, x, y)) draw();
  };
  // A wheel is a zoom about the pointer, and the camera keeps the picture under the
  // pointer still; `0` puts it back. Both go straight to wasm: the page does not own
  // the camera any more than it owns the layout.
  // A click picks the token under the pointer — the camera that drew it is the one that
  // decides what is under it, so this cannot disagree with the picture.
  canvas.addEventListener("click", (e) => {
    if (ex.deck_click(e.offsetX, e.offsetY)) draw();
  });
  window.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      const factor = Math.exp(-e.deltaY / 400);
      if (ex.deck_zoom_at(factor, e.offsetX, e.offsetY)) draw();
    },
    { passive: false },
  );
  fit();
  if (follow) watch();
  /** The same path a real key takes, for a probe with no keyboard. */
  window.__press = (code) => {
    const changed = ex.deck_press(code);
    if (changed) draw();
    return changed;
  };
  draw();
  what.textContent = graphURL;
  document.title = "deck ok: " + window.__commands;

  if (attempt) {
    const ink = () => window.__ink ?? -1;
    const cam = () =>
      `${ex.deck_scale().toFixed(3)}@${ex.deck_origin(0).toFixed(0)},${ex.deck_origin(1).toFixed(0)}`;
    // The page point under a screen point: what a zoom about that point must hold still.
    // `View` keeps the origin in PAGE units (the page point at screen 0,0), so the page
    // point under a screen point is `screen / scale + origin` — not the inverse.
    const under = (x, y) => [
      x / ex.deck_scale() + ex.deck_origin(0),
      y / ex.deck_scale() + ex.deck_origin(1),
    ];
    const pair = (p) => `${p[0].toFixed(1)},${p[1].toFixed(1)}`;
    const cstr = (ptr) => {
      const m = mem();
      let end = ptr;
      while (m[end] !== 0) end++;
      return new TextDecoder().decode(m.slice(ptr, end));
    };
    const before = ink();
    const camBefore = cam();
    let note = "";
    if (attempt === "wheel") {
      // The same event the wheel listener takes; a synthetic one has no pointer, so it
      // zooms about the top-left, which is still the camera's path.
      window.dispatchEvent(new WheelEvent("wheel", { deltaY: -240, clientX: 0, clientY: 0 }));
    } else if (attempt === "out") {
      // Zooming out is the direction this tool offers: 1:1 is the ceiling, and a large
      // picture is read as an outline first.
      window.dispatchEvent(new WheelEvent("wheel", { deltaY: 240, clientX: 0, clientY: 0 }));
    } else if (attempt === "anchor") {
      // Zoom about a point that is not the origin: the picture under it must not move.
      const a = [300, 200];
      const was = under(a[0], a[1]);
      window.__zoom(0.6, a[0], a[1]);
      const now = under(a[0], a[1]);
      note = `under(${a}) ${pair(was)} -> ${pair(now)}`;
    } else if (attempt === "listener") {
      // A wheel sent at the canvas, to prove the listener is wired to the pointer at all.
      const s0 = ex.deck_scale();
      canvas.dispatchEvent(
        new WheelEvent("wheel", { deltaY: 240, clientX: 120, clientY: 90, bubbles: true }),
      );
      note = `listener ${s0.toFixed(3)} -> ${ex.deck_scale().toFixed(3)}`;
    } else if (attempt === "search") {
      for (const ch of "/total") window.__press(ch.codePointAt(0));
      window.__press(13);
    } else if (attempt === "layout") {
      // `l` is the layout key: the other diagram is a different size, so the camera has to
      // move with it or half of it is off screen.
      window.__press("l".codePointAt(0));
      const p = ex.deck_layout();
      const m = mem();
      let end = p;
      while (m[end] !== 0) end++;
      note = `layout ${new TextDecoder().decode(m.slice(p, end))}`;
    } else if (attempt === "click") {
      // The middle of the canvas: at 1:1 a page that fits is centred, so this is a token
      // rather than a margin.
      const at = [canvas.width / 2, canvas.height / 2];
      canvas.dispatchEvent(
        new MouseEvent("click", {
          clientX: at[0],
          clientY: at[1],
          bubbles: true,
        }),
      );
      note = `picked \`${cstr(ex.deck_selected())}\``;
    } else if (attempt === "fit") {
      window.__fit();
    }
    document.title = `try ${attempt}: ink ${before} -> ${ink()}, camera ${camBefore} -> ${cam()}${note ? ", " + note : ""}`;
  }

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

  // The page is exactly as big as the layout says. A floor (320x240) used to leave the
  // picture sitting in the corner of empty paper — a 360x79 railroad in a 360x240 canvas
  // reads as "drawn small" when it is drawn right, the paper is what was wrong. The
  // aspect is the layout's business; the stylesheet's `max-width: 100%` is what keeps a
  // wide page on a narrow screen.
  canvas.width = Math.max(1, Math.ceil(f(0)));
  canvas.height = Math.max(1, Math.ceil(f(4)));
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
  // A cheap fingerprint of the picture: two layouts that draw the same number of
  // shapes are still different pictures, and a probe wants to know which.
  let sum = 0;
  for (let i = 0; i < bytes.length; i += 1) sum = (sum * 31 + bytes[i]) >>> 0;
  window.__sum = sum;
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
  // `0` is the camera's own key: fit the page to the window again.
  if (e.key === "0") return window.__fit();
  if (ex.deck_press(code)) draw();
}

// Watching a journal that is still being written: fetch it again, hand the bytes to
// wasm, and redraw if anything landed. Polling a file is the page's stand-in for the
// channel a window gets from `--follow` — the deck cannot tell the difference,
// because both arrive as entries at the end of the log.
async function watch() {
  try {
    const r = await fetch(`${journalURL}?t=${Date.now()}`);
    if (r.ok) {
      const bytes = new Uint8Array(await r.arrayBuffer());
      const at = ex.deck_in(bytes.byteLength);
      mem().set(bytes, at);
      // Only the bytes that arrived are parsed: the tail keeps its place in the file and
      // its name table, so a long run costs a poll what it grew by.
      if (ex.deck_tail(bytes.byteLength)) {
        draw();
        document.title = `deck ok: ${window.__commands}`;
      }
    }
  } catch (e) {
    console.error(e);
  }
  setTimeout(watch, poll);
}

start().catch((e) => {
  console.error(e);
  document.title = "deck failed: " + e.message;
});
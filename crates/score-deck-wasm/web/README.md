# The page

`deck.html` is the browser host. It needs three things in the same directory, served
over HTTP (`file://` will not fetch the wasm):

```
score_deck_wasm.wasm     cargo build -p score-deck-wasm --target wasm32-unknown-unknown --release
                         (target/wasm32-unknown-unknown/release/, copied here)
x.scg                    score compile x.score > x.scg
run.jrn                  score run x.score --journal run.jrn        (optional: no log, no tokens)
```

Then open `deck.html?graph=x.scg&journal=run.jrn` — the names default to `ring.scg`
and `run.jrn`. With `&follow=1&poll=250` the page re-reads the journal on a timer and
redraws when firings land, so a run being written elsewhere (`score run … --journal
run.jrn --budget N`, or a host that appends) fills the picture as it goes; only the
entries past the ones already on screen are added, and a playhead you scrubbed back
stays where you put it. Keys: `/` find, `Tab` commit, `r` rename, `n` node, `e` edge,
`t` table, `l` layout, `←` `→` playhead, `Ctrl+Z` undo, `0` fit, wheel zoom.

The window is the frame. On open — and on every resize — the page tells wasm how big
it is, and the camera fits the drawing into it: 1:1 is the ceiling, so a small page is
centred and a large one is shown shrunk, readable as an outline first. The wheel zooms
about the pointer (whatever was under it stays under it); `0` fits again. Nothing
above 1:1 is offered on purpose — window pixels and page units share no unit, and
enlarging would only make type big.

A probe with no hands can drive the page from the URL: `?try=wheel|out|search|fit` runs
the same events a person would and puts the outcome in the title — ink before and after,
plus `deck_scale`/`deck_origin`, which exist so a headless run can say whether the camera
moved. What a fit does depends on the page: at 1:1 it only pans (enlarging is not
offered), and a page that had to be shrunk to fit the window zooms back in to 1:1.

Nothing here decides anything: the picture arrives as bytes from
`score_deck::host_canvas` and the keys go back as codes to `deck_press`
([ADR-0002](../../../docs/adr/0002-deck-one-crate-two-hosts.md) §1). `?ink=1` makes
the page count the pixels it painted that are not paper, which is what a probe with no
eyes uses; leave it off and nothing is read back from the canvas.
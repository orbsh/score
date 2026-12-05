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
`t` table, `l` layout, `←` `→` playhead, `Ctrl+Z` undo.

Nothing here decides anything: the picture arrives as bytes from
`score_deck::host_canvas` and the keys go back as codes to `deck_press`
([ADR-0002](../../../docs/adr/0002-deck-one-crate-two-hosts.md) §1). `?ink=1` makes
the page count the pixels it painted that are not paper, which is what a probe with no
eyes uses; leave it off and nothing is read back from the canvas.
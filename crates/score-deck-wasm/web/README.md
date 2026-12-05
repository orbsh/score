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
and `run.jrn`.

Nothing here decides anything: the picture arrives as bytes from
`score_deck::host_canvas` and the keys go back as codes to `deck_press`
([ADR-0002](../../../docs/adr/0002-deck-one-crate-two-hosts.md) §1). `?ink=1` makes
the page count the pixels it painted that are not paper, which is what a probe with no
eyes uses; leave it off and nothing is read back from the canvas.
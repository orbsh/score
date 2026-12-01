# score

English | [中文](README.zh-CN.md)

A graph-first language: the language is a binary graph, and text is one source that generates it. **Status: design draft with a first vertical slice** — the parser, the validator and a single-threaded worklist runtime live under `crates/`; the order is in [docs/PLAN.md](docs/PLAN.md).

Design: [docs/ideas/](docs/ideas/README.md) — one document per idea; retired ones live under docs/ideas/retired/ (written in Chinese). The pre-split long draft stays at [docs/design.md](docs/design.md) as history.

Positioning: [docs/ideas/94-value-proposition.md](docs/ideas/94-value-proposition.md) — code generation is cheap now, so the cost that decides is the cost of a wrong step; a statically checked, resumable, parallel plan is the layer that bash and Python glue do badly.

## Where it sits

Three layers, and the cost of the split lands on the host: a host language implements the engine; the operation table the engine exports is the surface of the mechanism — enumerable, typed, bounded; the graph is the policy — which steps, under which conditions, in what order.

Mechanism over policy, concretely: the engine does not embed a script that can do anything. It splits itself into an operation table and hands the part that changes to the graph. The classic form of the rule is "expose the mechanism, let the caller supply the policy", and the usual channel is a config file or a script. What changes here is the channel, and the reason is representation, not capability. A script can hold policy, but no part of a script is only policy: implementation and order share one representation, and the line between them is a convention. A graph has nowhere to write an implementation, so the line is drawn by the representation itself.

Two vantage points. **A flowgraph** is the inside predicate — steps, edges, scheduling, journal: what it is. **Policy** is the outside predicate — behaviour changes without touching the core, and the result stays readable, pausable, replaceable: what it is to the host. One artifact under two subjects, so "is this policy?" has no intrinsic answer. It is a relation, not a category.

Two consequences. Turning a system into an operation table is work on the host side, not in this language — that is the adoption cost, and why a thin tool library is the ceiling of a first release (`73`). And what policy can say is bounded by the mechanism surface: a missing operation cannot be written at all, so it never fails in `validate` — people reshape the policy around what exists, and the policy comes out crooked.

## Running the slice

```
cargo run -p score-cli -- validate examples/sum.score
cargo run -p score-cli -- run examples/sum.score --trace
cargo run -p score-cli -- run examples/entry.score --in budget=3   # a program's entry
cargo run -p score-cli -- run examples/sum.score --journal /tmp/run.jsonl
cargo run -p score-cli -- run examples/sum.score --resume /tmp/run.jsonl --journal /tmp/run2.jsonl
cargo run -p score-cli -- graph examples/sum.score    # the graph as a listing
cargo run -p score-cli -- source examples/sum.score   # the graph as source that parses back
```

Every error names where it came from. A parse error carries the line in the file as written (`` line 4: expected `:` after `broken` ``) — counting the token-bearing lines instead would report the wrong one as soon as a comment or a blank line got in the way — and an error inside a `def` body carries the body's own line in the file, labelled once. Later errors name the node *and* still carry the line — `line 2: input `b.b` has no source`, `` line 2: branch on `s.out` has conditions but no `[*]` arm `` — because a name alone is a grep, and the parser's own names (`lit_3`, `print_1`) are nothing to grep for. A name may be declared once. A second `def`, `struct`, `enum`, `const`, step or struct field of the same name is refused — it used to replace the first in silence, so a file that said two things left the machine quietly holding one — and so is a step wearing the name of a def or a type, which would make every use of that name a guess. The same for an argument given twice (`f(a: n, a: 2)`, and a `match` with two arms for one variant), for a parameter named twice in a signature or sharing the exit's name, for a `const` and a step in one name, and for one attribute written twice on one element.

A guard is read, not trusted: both sides of a comparison are static — a port's type and a literal's — so `` n -[out > "x"]-> `` is refused at line 2 (`>` compares Int with Int or Text with Text, got Int and Text) and `` -[out]-> `` is refused as a condition that is not a Bool, instead of both dying at the first arrival with a message naming no line. Where a port is dynamic (`Record`, `Any`, a union) the question cannot be settled by reading, and the runtime answers it.

A port name is a typo nearly every time it is wrong, so the complaint lists what the step does take — `` line 2: `at` has no input port `i`; it takes `xs`, `index` ``, and a container adds the body's own parameters to that list. A run that fails says which node and where: `` `big` (line 2): `add` overflows: 9223372036854775807 + 1 ``. The line is not part of what a node is: moving a node down the file leaves the fingerprint alone, so a journal still resumes the program.

Flags take their value either way — `--journal <path>` or `--journal=<path>` — and a flag the tool does not know is refused rather than read as a file name, since a silently ignored flag leaves a run that looks like it did what was asked.

The journal is one JSON line per firing (`seq`, `node`, `op`, `port`, `value`) — `op` is the operator a node carries, so a call is recorded under its def's name and a resume can match it against the graph. The file sits under a header carrying the graph's fingerprint and the value the run was given at its entry. `--resume` seeds a run from such a file: the recorded values go back into their slots, and only the arrivals that were still in flight are laid back along their edges — a value a consumer already took is not delivered twice, and no node is re-executed for it. What is left runs. A journal from a different graph is refused outright, so an edited program cannot be resumed. An effect that already happened is read back rather than repeated: `rand` records the number it produced, so a resumed run carries that number forward instead of rolling a second one — a resume continues the run a crash interrupted rather than starting a different one that happens to share its journal; a fresh run may of course roll something else. against stale values. Only the root frame is journaled: a def call is one `call` line, whatever its body did.

A ring carries its progress in its own value: what comes back on the back edge is the state, so the journal needs no separate line for it. A journal cut in the middle leaves a node holding an arrival it never took — its producer fired after it did — and that node runs again, so the ring keeps turning from where it stopped instead of starting over or standing still. Which edge an arrival is on is read from the journal, not guessed: a conditional edge carries it only if its condition held at that point, and a `[*]` edge only if none of its siblings held — the two are one decision, so the edges out of a producer are judged together before any of them is called arrived. A complete journal leaves nothing in flight, and a resumed run does nothing.

`graph` prints the parsed graph back as text: the declarations and def signatures, then every node with its ports and arguments, then every edge with its guard — what validation sees.

A step is a call with arguments, and an argument is a name or a literal: `k = keys(r: x)` makes a node, `print(value: k)` reads it. A call cannot sit inside another call's argument — `print(value: keys(r: x))` is refused, and the refusal names the node to write instead — because nesting in this language is an edge, and an edge is the thing a graph can show, check and resume. A chain is a line of its own for the same reason: `n -> double -> print` is three nodes and two edges, while `x = ` takes one call, so `x = n -> double` is refused rather than guessed at.

Two passes, neither optional: parsing checks the text against the declarations it has read (does this def have that parameter, does this variant carry that field, do the match arms agree, does the argument's type fit the port — a field read included), and validation checks the assembled graph (every port exists, a `[*]` arm for every conditional branch, a condition on every back edge, and the type that travels along each edge). `score` runs both before doing anything, so "checked" means runnable. There is no type inference: every type is either declared by the program or recorded while reading it, and `types::known_ty` only looks the answer up.

Implemented today: the v0 surface (bindings, `<in|out>` ports, `->` / `-->` / `-[cond]->`, `const`, `input` as the program's one entry, `def` as a call node over a shared body with one exit), validation (ports, types, a `[*]` arm for every conditional branch, a condition on every back edge), list and record values, and a worklist runtime with fifty-seven in-process operators (`lit`, `add`, `sub`, `mul`, `div`, `mod`, `min`, `max`, `abs`, `not`, `and`, `or`, `upper`, `trim`, `split`, `replace`, `contains`, `len`, `print`, `rand`, `range`, `sum`, `join`, `at`, `take`, `drop`, `sort`, `sort_by`, `group_by`, `reverse`, `push`, `cat`, `map`, `fold`, `filter`, `any`, `all`, `gt`, `lt`, `le`, `ge`, `ne`, `select`, `zip`, `collect`, `eq`, `to_text`, `to_int`, `record`, `get`, `put`, `del`, `keys`, `has`, `tag`, `to_json`, `id`), plus `match` for sums over def bodies.

A program has one entry: `input purchase: Purchase` declares a source node whose type is the declaration, and a run supplies the value (`--in purchase={"sku":"a","qty":3}`). A run that supplies nothing is refused rather than run on a guess — the declared type is a promise about what the run means — and one entry is enough for any program, because several things arrive as one record or one struct. The entry is where the static half meets dynamic data, so it is the one place a shape is checked against values: a declared `struct` is admitted when the record has exactly its fields, each admitted in turn, a list is walked element by element (so a `List<Int>` entry cannot smuggle a text past the promise — the refusal names the index), and a refusal names the path (`` `purchase.buyer.name` is missing: `Buyer` declares it as Text ``, `` `purchase.coupon` is not a field of `Purchase` ``, `` `purchase.buyer.name` is Text here, and this run gives it Int ``). A sum cannot come in: its tag does not survive the crossing, so pass the payload. The entry is not a step — it never fires — but the journal carries it in its header, because a run's entry is part of what happened: a resume takes it from there instead of asking for it again, and a `--in` that disagrees with the journal is refused (`` the journal ran with `budget` = 2, and this resume gives 7 ``), since that would be a different run wearing the same history.

Integers are 64-bit and their arithmetic is checked: `add`, `sub`, `mul`, `div`, `mod`, `sum` and `abs` stop the run with `` `mul` overflows: 9223372036854775807 * 2 `` instead of wrapping. Wrapping would hand a policy a silently wrong number, and an unchecked `+` panics in a debug build while wrapping in a release one — the same program behaving two ways.

A record is the dynamic side of data: an object whose shape the checker does not know, the way `serde_json`'s object is dynamic. It is built from its arguments (`r = record(name: "ada", age: 36)`), and its static type is `Record` with no fields — deliberately, so `get` on it always yields Any. Its keys may be computed values, not only names written in the source: `put(r, key, value)` returns a new object with that key set, `keys` lists them in order, `has` asks whether one is there. `get` also reads a tagged value's field, and `tag` returns its variant name — the unchecked way to look inside a sum, next to `match`.

Lists grow: `push(xs, v)` appends one value, `cat(a, b)` joins two of the same shape end to end — two texts or two lists, and the checker narrows the result to what both sides are, so `cat` of two `List<Int>` is a `List<Int>`. Mixing a text with a list is refused by name. A `push` says what the list holds afterwards: onto a `List<Int>` an int keeps it a `List<Int>` while a text makes it a `List<Int | Text>`, so the widening is visible at the port that receives it. A list built from an empty one still stays `List<Any>` until something says what it holds.

`to_text` renders any value the way `print` does, and `to_int` reads an integer back out of a text — trimmed, and an error naming the text when it cannot. Without them nothing could cross between the two halves of the value world.

The reader behind both is bounded rather than trusting: nesting past 128 levels is refused (`the value nests deeper than 128 levels`) instead of taking the process down with a stack overflow, and UTF-16 surrogate pairs are read as the character they spell while half a pair is refused. An entry that is not a value comes back as a message.

`to_json` is the way out: the same encoding the journal writes, so a program's answer can be read back by `--in` or by a resume, and a variant comes out as `{"variant":"Circle","fields":{"r":2}}` — the one shape that survives the trip. There is no `from_json` inside a program, deliberately: reading arbitrary JSON needs one dynamic type to hold all of it (the `serde_json::Value` shape this language does not have), so JSON enters at the boundary, where the program has already said what shape it expects, and leaves as text.

Text comes apart again: `trim` shaves the ends, `split` cuts on a separator into a `List<Text>` (an empty text is one empty piece, so the pieces always join back to what came in; splitting on nothing is refused), `replace` swaps every occurrence of something that is not empty, and `contains` asks. `len` still counts characters, which is why a text and a list share the operator.

`range(n: 3)` counts elements, and where they start and how they step are optional inputs: unwired they are 0 and 1, so it is the range it always was, while `range(n: 3, from: 5, step: 10)` is `[5, 15, 25]` and a negative step counts down. An optional input is what a second operator name would otherwise be for. A negative literal is written as it looks, `-3`, in an argument position — the one place a minus can begin a value, since there are no expressions there.

A struct is the static side: a declared shape with typed fields, nominal (`Person` is not any other record). Reading a field off it whose key is written out carries that field's type, and a key it does not declare is an error: `` `x` reads `nmae`, which `Person` does not have ``. The dynamic operators refuse it — `put(r: p, …)` on a `Person` is a type error — so a dictionary cannot quietly eat a structure.

Types are declared with braces, like the rest of the language: `enum Shape { Circle { r: Int } Rect { w: Int, h: Int } }` and `struct Person { name: Text, age: Int }`. A declaration may fit on its line or spread over several — one variant or field per line, with or without commas — and both read to the same graph. A variant name is also the port its value leaves on, so `c = Circle(r: 3)` is read at `c`'s `Circle` port; a struct name is its own constructor and yields a record.

A declared type can be named on a port: `def describe(s: Shape) -> (out: Text)`. A name the program does not declare is rejected, since the parser cannot tell a typo from a type. A list names what it holds — `List<Int>`, or `List<Any>` when nobody says — and the element is checked: `range` produces `List<Int>`, so passing it where `List<Text>` is wanted is refused. A port can also say "either of these": `x: Text | List<Any>` is an unnamed sum whose tag is the value's own kind — not a sum a program declares (that is `enum`, and only `enum` is what `match` reads), just the way one operator answers for two shapes without taking a second name. Nothing narrows such a union on the way through; `cat` narrows only because both of its sides have to agree, and it does so in the checker. `Record` still carries no field types. A literal carries its own: `lit(value: 5)` is an `Int`, so a port or a `when:` that wants a `Bool` is refused while the program is read rather than at the first fire.

Sums are consumed by `match`, which names one def per variant: `m = match(on: s, Circle: circle, Rect: rect)`. The arm runs with the payload's fields seeded into its parameters by name, so an arm's parameters must be the variant's fields, in order. Every variant has to be named — a missing arm is a validation error, and so is an arm that is not a variant of that sum — unless the match has a default arm, `[*]: g`, which covers whatever is left out. A default takes no parameters: each variant carries different fields, so it cannot see the payload, and an arm that needs it is a real arm. The value matched on must tell validation which sum it is: either it comes from a constructor (directly or through a def), or it is a parameter whose declared type is that sum — `def area_of(s: Shape)` can match on `s`, which is what makes a visitor writable at all. An arm may name any def declared before the match, including one declared outside the body the match sits in. The arms must also agree on the type they produce, and that type becomes the node's, so an edge out of a `match` is checked like any other.

Attributes are compile-time tags written `@name` or `@name(value)` in front of an element — on their own line above it, or inline before it — and today only `@doc("…")` and `@tag(x)` exist. An attribute never becomes a value and never changes what a run does, so it stays out of the graph fingerprint; an unknown name is a parse error rather than a word that is silently ignored, and an attribute with nothing after it is an error too.

`map` and `fold` take a def as their body: the def's graph is cloned once as a template whose param nodes the runtime seeds, and it runs once per element (`fold` threads the accumulator through the same body, and its result is what the body declared for it — a `fold` accumulating `Int` is an `Int`, not `Any`). `at` gives back what the list holds, for the same reason: `at` on a `List<Int>` is an `Int`. `map` gives back a `List` of what the def declares as its output — a body promising `Int` makes `List<Int>`, so handing it to a `List<Text>` port is refused while the program is read — and `filter`, `take`, `drop`, `reverse`, `sort` and `sort_by` keep the element type of the list they were given, because they cut or reorder rather than reshape. `filter`, `any` and `all` take the same template and read a Bool from it; `sort_by` reads a key from it and sorts the list by those keys with the same stability as `sort` (Int or Text keys, never both — one list cannot be ordered two ways). `group_by` reads the same key and returns one record per key — `{key, items}` — in the order the keys first showed up, with the items in their original order. Parameters past the element (and past `fold`'s accumulator) are bound by name at the call site — `filter(f: over, xs: xs, limit: t)` — so the body reads them as ordinary parameters; nothing is captured behind the graph's back.

A def is either called with arguments (`m = double(x: n)`) or entered from a chain (`n -> double -> print`): a single-parameter def takes the chained value by default, a wider one names the entry port with `<param|>`. Chaining and an argument for the same parameter is an error. It leaves through one exit: a def that has to hand back two things builds one value — a record or a struct — so a call site always reads one port and cannot choose a different view of the same call. A def that hands a value back unchanged says so with a step — `out = id(v: x)` — because there are no aliases: `b = a` is refused rather than dropped, since a name here is a step and a step is what the journal, the renderer and a resume can key on.

A call is one node whose operator is the def's name, and the def's body is kept once in the graph (`Graph.defs`) and run for every call. That is what makes recursion possible at all: a body may name its own def, because the signature is registered before the body is read. The runtime keeps a frame per running body — its own values, stamps and ring progress — so two calls of the same def never share state, and the stack is a heap vector, not the Rust call stack. A frame deeper than 1000 is reported as a run that is not settling.

`not`, `and` and `or` exist as nodes so a Bool can be computed rather than only written inside a guard — and they do not short-circuit, which a guard's `&&` does. A node fires when both of its inputs have arrived, so a false left side of `and` does not make the node false: the node simply never fires, and nothing downstream of it runs. That is not a defect to be fixed later; it is the same rule that makes an unentered arm cheap.

A recursion stops because an arm is never entered, not because it is cheap. Any node may carry `when: <Bool>`: the node reads the condition before it fires and simply does not fire when it is false — so a call sitting behind `when: n > 1` does not unfold once `n` reaches 1. `select` still chooses between two values that were both computed, which is a different thing. A node that never fires is not an error; the other side of a merge supplies the value (`examples/recursion.score` is a factorial). A node's output still has one producer, and two edges into one port are a merge: each arrival is its own turn. The frame stack is a heap vector capped at 1000 frames, and going past it is reported as a run that is not settling — a safety net in the interpreter, not a property of the language.

Rings are graph cycles that end on a condition: `acc -[n < 3]-> acc<a|>` carries the value back into its own input while the condition holds, and a plain edge into the same port supplies the first value. The runtime fires a node again only when one of its input stamps moved, so an ordinary program behaves as before while a ring turns until the condition fails. A cycle whose back edge carries no condition is rejected by validation; a ring whose condition never fails is a service run, not an error.

An arrival on a slot whose node has not used the value in front of it is queued, not dropped, so every arrival gets its own turn — that queue is what `zip` pairs from and what `collect` counts. A slot holds 1024 waiting values; a `collect` that asks for more lifts the ceiling to its own `n`. Going past it stops the run and names the slot: a producer that outruns its consumer is a rate assumption that does not hold, and dropping values quietly would hide it.

Not implemented yet: okm sources (the okm query layer is an idea parked for later). Neither `List` nor `Record` carries its full member types beyond the element of a list: `Record` stands for "a record of anything" until `Ty` becomes a recursive type. A sum, on the other hand, is closed: validate enumerates its variants and refuses a `match` that leaves one out, so adding a variant breaks every match that does not have a `[*]` arm — which is the point of declaring one.

Core proposition: the semantics is a graph — steps, control edges, subgraphs — and a run is the append-only log of what fired. A step fires when its inputs resolve; nothing is ordered by its position in the text. Subgraphs are the language's functions: a named graph with a typed signature, instantiated by wiring and inlined before it runs. A step's arguments are literals or references to other steps' ports; the only place an expression appears is an edge predicate. The artifact is the graph's binary form: text is a front end that generates it, rendering is a projection of the same bytes, and a subgraph exported from a graph store is a program without a conversion step.

The Lisp correspondence, stated precisely: Lisp gives a program a list representation, and the list is not the semantics — the AST is. Here the binary graph is both the semantics and the interchange format, which Lisp does not have (its AST lives in memory). The gain is not macros but structure: the same program can be rendered, folded level by level, resumed from its document, audited edge by edge, and stored as the graph it is.

Both directions of that identity carry weight, and neither is a detail. Data is code: a subgraph exported from a graph store is a program as soon as it passes validation — policy is not rewritten as a script, it already exists as data, and exporting it is the core case rather than a side effect. Code is data: a change is a node added, an edge re-pointed or an argument replaced, checked against typed ports — not a patch applied to text. A text edit fails silently (the neighbouring line, the second match of the pattern, the indentation that carries meaning); a structural edit fails in validation, and reviewing a change means reviewing structure, not layout.

Layers:

```
layer   what it is                                                        rules live in
graph   steps, kinds, control edges, subgraph signatures                the binary plan format; schematic implements the fold today
text    front ends that generate that binary (KDL, JSON, an editor)       this project (docs/ideas)
leaf    the expression language, used at edge predicates                  this project; evaluated by the executor
```

Constraints that follow from the graph being the source of truth:

- A subgraph's inside never connects to its outside except through its typed ports — otherwise collapsing it would hide edges and the drawing would lie (`84`).
- There is no call stack: instantiation is inlined at validate time with depth and instance caps, so expansion is a bounded worklist, not a fixed point (`83`, `57`).
- A `request` step may wait for days, so any lower artifact needs a resumable frame or the run document as its continuation (`85`).
- The model is schematic's, extended in schematic — never a second parallel model — so a later engine replacement swaps `validate`/`ready`/`advance`, not the format (`87`).

## The leaf

The leaf is a pure expression language with one place in the model: an edge's `when` predicate (`x > 5`). The declaration door lowers a predicate to a selector node, so the kernel still only sees labels and `*`. Node arguments are literals or references — computation is drawn as nodes (`88`) — and whether arguments may also take expressions is a policy, not a mechanism.

The expression surface is the one the earlier drafts described (a call is receiver + name + the arguments the declaration states; a type is data shape + a set of trait labels); the modules, traits and backend chapters do not apply. Evaluation belongs to the executor: a tree walk first, a bytecode evaluator only if measurement asks for one (`77`, `79`).

## Layout

```
docs/
├── ideas/          一个想法一份文档（允许冲突，没有终态）
│   └── retired/    不采用的方案，头部写为什么
├── reference/      语法总表与示例程序（谓词表达式）
└── design.md       拆分前的长文，保留备查

README.md
README.zh-CN.md
```

Read [docs/README.md](docs/README.md) for the layout rule, or jump to [docs/ideas/README.md](docs/ideas/README.md) for the idea index.

## Name

score: a joint that interweaves two ends into one continuous thing — the half-twist that makes a ribbon one-sided, and the operation that inlines a subgraph into its host. The Möbius strip is the image, but its name is a person's; the joint is the half that has a common name. On disk everything is ASCII: `score`, `script.score`.
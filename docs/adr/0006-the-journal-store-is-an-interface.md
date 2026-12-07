# 0006 — journal 的存储接口：先定读写语义，后选后端

**状态**：在用（2026-12-02；2026-12-03 接口落地：`Recorder` + `File` + `Silent`；2026-12-04 读侧也走接口、`fsync` 落成 50ms 时间窗、JSON Lines 作为可读形态、分段日志与启动快照落成版本 4；2026-12-04 每条记录带自己的 checksum（版本 5）、文件后端按快照自动压实；okm-series 后端按裁决不接）。**日期**：2026-12-02

## 背景

journal 今天的形态是一份二进制记录（`SCRJ` + 版本号 + 指纹 + 入口值，之后一次发火一条记录），续跑读它、重放它。一条记录是什么，由 [0016](0016-a-firing-is-not-always-a-value.md) 定：现在写的是版本 5（版本 5 只加了一样东西：每条记录末尾一个 32 位 FNV-1a，对它自己的字节），五种记录（`Fired`/`Park`/`Answer`/`Yield`/`From`）：前三种已经有人产，`Yield` 是 `yield` 走的值，`From` 是一段的开头（见 §4）。候选后端是 okm-series 这类时序存储——问题在于：一条 journal 的读法是**从头重放到 seq**，是全序前缀，不是按时间窗口查询；它要存的是结构化 `Value`，不是数值列。

## 裁决

**裁决 —— 先把 journal 的读写语义定成接口，后端可换；okm-series 只是候选之一，不满足判据就不接。**

### 1. 三个方法（已落地）

```rust
pub trait Recorder {
    /// 头部：版本、图的指纹、这次 run 在入口拿到的值。一次 run 一次，在第一条 entry 之前。
    fn begin(&mut self, graph: u64, inputs: &BTreeMap<String, Value>) -> Result<(), String>;
    /// 一个阶段的 entry，按发火顺序。跑起来就交，所以被杀掉时留下做过的步。
    fn save(&mut self, records: &[Record]) -> Result<(), String>;
    /// 存到此刻的全部；`None` 表示这个记录器什么都没留。
    fn load(&mut self) -> Result<Option<Journal>, String>;
    // `load_from(seq)`: 从 seq 之前最近的那个快照起，到末尾。默认实现读整份再裁剪，
    // 分段后端可以覆写它、跳过前面几段。
    fn load_from(&mut self, seq: usize) -> Result<Option<Journal>, String> { … }
}
```

原先写的是 `append(entry)` / `read_prefix(seq)` / `header()`——那是从引擎看过去的三个动作。落地的形状把「谁写」交给宿主（引擎只把 entry 交出来），并且 `save` 收一批而不是一条：一个阶段本来就在 `commit` 里合并（[0012](0012-a-run-is-an-instance-of-phases.md)），批就是后端的 flush 单位；单条落盘的实现里循环即可。

### 2. 判据：三条，缺一不接

- **追加写**：跑起来时逐条落，不必等跑完（这也是「崩溃可救」的前置，见下）。
- **带指纹头与版本号**：指纹不符要能拒绝；版本号决定怎么读。
- **一条 run 一个名字**：前缀就是 key 的前缀，不需要在库里做关联查询。

### 3. 文件后端与它并列，不是旧物

今天的文件实现是 `journal::File`——`Recorder` 的一个实现：二进制（字段固定、名字按编号、记录自带长度），开跑时截断，逐批 flush。不记的宿主用 `journal::Silent`（`save` 空操作，`load` 交回 `None`），这是没有 `--journal` 时的默认。`journal::Feed` 是引擎 sink 与记录器之间的那三行胶水（把第一个失败记下来，因为 sink 不能报错）；`Journal::check(fingerprint)` 把「这份日志是不是这个程序」收在一处，命令行与宿主共用。文件与任何后端是同一层，`resume` 不认后端。

### 4. 分段：一段的起点是一种记录（2026-12-04）

日志会变长，而「从头重放」的成本随它涨。轮换要成立，新的一段就不能只带自己的条目——它得带**起点**，否则续跑还是得回去读全部历史，轮换等于没做。

所以起点是一种记录：`Record::From(Snapshot)`，版本 4 加的这一种。它写的是根帧此刻的状态——各槽的值与戳、队列、已消耗的戳、哪些节点发过火与发火时的戳、seeded、等条件决定的到达、游标、顺序，以及还等着答案的 step（token、key、戳）。`rebuild` 见到它就把帧换成它描述的样子，**之前的一条都不看**：这就是「一段能独立续」的判据，也是它存在的理由。

写它的前提是根帧就是全部状态，所以 `Instance::snapshot()` 在三件事上拒绝：有 phase 在宿主手里、有调用还开着（`frames.len() > 1`）、有调用欠着值。切段只在阶段边界发生，这三条在那里本来成立。

`journal::Segments` 因此**不是** `Recorder`：切段要状态，而状态不在记录器的输入里（它只收记录）。宿主驱动 run、`Instance::snapshot()` 给状态、`Segments::next` 开下一段——`Recorder::load` 也没有意义（读哪一段？），所以它不进那个 trait。

**压实是同一件事的一点特例**：一段的最小形状是「头部 + 一条 `From`」，所以「把一个长日志换成它的状态」不需要新机制——重放它、取 `Instance::snapshot()`、把这一条写进新文件（`score compact <program> <journal> [--out <path>]`）。压过之后续跑与没压过一样：`resume: 1 records already done`，然后从那个状态往下走。代价也写在这里：压实之后没有再压实的意义，而没压实的那条历史此后不存在了——这不是日志的归档，是日志的替代。

文件后端还会自己压实：`save` 之后若文件比上次压实大了 `COMPACT_AT`（1 MiB），它读回自己、取 `Journal::from_seq(usize::MAX)`、写到旁边的临时文件再 `rename` 覆盖（崩在中途，旧日志仍然是完整的）。它做不到上面那种「换成一条状态」——记录器手里只有记录，没有状态——所以自动压实丢的是**最新快照之前的记录**，快照之后的原样留着；而这一步正是分段本来就给的形状，只是不用等到切段。没有快照时它只记下这次的大小、什么都不改。

## 后果

- 时序库的强项（时间窗口、聚合、压缩）在这里大多用不上；它若同时满足全序前缀读，可以接，但不会因为「是时序库」而接。
- 「逐条落盘」与「崩溃可救」是同一个改动，已落地：`claim`/`submit` 把每条 entry 直接交给 sink，记录器当场追加。读侧同样走接口——命令行的 `--resume` 用 `journal::File::read`（只读，不建不截断）调 `Recorder::load`，不再绕过它直接读字节。
- `fsync` 按时间窗而不是按批发：`sync_all` 在这块盘上约 375µs，对「一个阶段只发一次 `lit`」的运行等于把 run 的成本翻倍（21 条的 `sundry`：2.8ms → 11.3ms）。取 50ms 的窗口——写过的批先进页缓存（进程被杀一条不丢），最多每 50ms 强制落盘一次（`SYNC_EVERY`），实测回到 3.2ms。整机掉电最多丢最后 50ms 的发火，这是明写的取舍。
- 分段与快照把「日志能有多长」从一次 run 里拿掉了：`--rotate <bytes>` 每段独立可续，续跑读最后一段就够。代价是每个段界多写一份状态，而状态里最贵的是队列——一个 `collect` 压着半批值时，那半批会跟着快照走。
- 后端的差异只体现在追加与读回的成本上；语义（顺序、指纹、版本）由接口与测试钉住。判据里原有一条「按 seq 读回任一前缀」删了：没有任何消费方要「历史某一刻的状态」，留着是空承诺。
- **2026-12-04 补一条**：删掉的是「任意前缀」，补上的是「不必重放快照之前的」。`Recorder::load_from(seq)` 交回从 seq 之前最近那个 `From` 起、到末尾的部分——快照替代它之前的一切（`rebuild` 见到它就替换状态），所以裁掉的是读者观察不到的。`Journal::from_seq` 是这条语义本身，默认实现「读整份再裁剪」对单文件成立；分段后端覆写它、跳过前面的段，才是这个方法的用处。命令行的 `--resume` 已经走它（`usize::MAX` = 最新的那个快照）。记录级 checksum 守的是 `a_record_whose_bytes_changed_is_named`（翻掉一条记录的最后一个字节，报的是「record 1 …… checksum」而不是「这份日志读不动」）；自动压实守的是 `a_journal_compacts_itself_once_a_snapshot_lets_it`（跨过阈值后文件从快照起，且压实之后追加的那条仍能读回——名字表跟着走了）。守 `from_seq` 的是 `a_snapshot_supersedes_the_records_before_it`（裁剪后的记录就是快照之后那一段；问的 seq 在快照之前则一条不丢；`File::read` 的 `load_from` 与 `Journal::from_seq` 同一答案）。

## 不做

- 不把 journal 变成按时间查询的东西：`seq` 是它的序，时间戳不是。
- 不为后端引入异步：今天一次 run 是同步的一趟，store 也是同步的。
- 不先实现 okm-series 后端再定接口。

## 验收

- 现在：文件实现全部测试（续跑、截断、版本号、指纹不符、`collect` 半批）继续绿。
- 接口已落地，三条测试在 `crates/score-core/tests/engine.rs`：`a_silent_recorder_keeps_nothing`（同样的 run，entry 一条不少，记录器交回 `None`）、`a_file_recorder_keeps_the_run_and_gives_it_back`（头带指纹、逐条相同、换一个指纹被 `check` 拒）、`a_file_opened_for_reading_gives_the_journal_back_and_nothing_else`（只读打开不建文件、不截断、写进去被拒，路径不存在时拒绝而不是当空日志）。
- 分段的验收两条：`a_segment_snapshot_is_a_run_that_can_carry_on`（跑到第 3 次发火 → 取快照 → 只写头部加一条 `From` → 续跑，条目与整跑同段尾部逐条相同、末态 values 相同），`a_segment_journal_is_resumable_from_its_last_segment`（`--rotate 60` 写出多段，最后一段的第一行是 `from`，`--resume` 它就能跑完）。
- 后端可换的验收有一份让步版：同一个 run 写成二进制与 JSON Lines 两种形式，读回来逐条相同（`a_journal_as_json_lines_reads_back_as_the_same_run`）——JSON Lines 不是第二个后端，是同一份记录的第二种形态，但它把「entry 集合与顺序不依赖存法」钉住了。真正的第二个后端（okm-series）按 2026-12-04 的裁决先不接。

## 语料扫查（2026-12-04）

一份日志能不能替代它记录的那次运行，靠一个测试说不清——测试挑例子，而这里要的是「每个例子都验过」。`scripts/journal_sweep.py` 对 `examples/` 下每个程序做两件事：直跑一遍；再用 `--budget 1` 起头、反复 `--resume` 直到收尾，把题停顿之间拼起来。两次的 `print` 输出逐字节比。

47 个例子里 43 个一致。四个不一致，各是各的原因：

- `bound`：它本来就在演示一个被拒绝的调用（`no method \`recall\``），命令行的方法表里没有它，所以这个例子不进比对——扫查把它记成 `expected-failure`，并把那一句钉住，别的错也算失败。
- `roll`：取 `rand`，差值分两层。**已经掷出的值不会被重掷**：它在日志里，回放看到的就是它（例子的注释承诺的就是这条，`complete_ok` 守着）。但**恢复之后才发生的那次掷**，从一个新的生成器开始——生成器在宿主的 `rand` 集合里，不在日志里，与 ADR-0012 §5「引擎没有生命周期」同一条边界。扫查把它记成 `host-state`，不是差异。
- `literal_value` 与 `sundry`：打印的**顺序**变了，集合没变（`literal_value` 里 `a` 从第二个挪到最后一个；`sundry` 里 `High` 与 `7` 互换）。两处都发生在同一次提交内的多条打印之间，一次一步地停在相位中间再续跑，就把这批打印分到了两半，两半的顺序不再与直跑同序——这正是 ADR-0012 §3「相位内部的顺序不是承诺」在语料上的样子，不是回放丢了值。

`roll` 的这一层可以由驱动侧收窄：`score run --seed <n>` 把种子交给 `Rand::seeded`，同一个种子的直跑逐字节相同（`a_seeded_run_gives_the_same_numbers_twice`；`7` 两次都是同一个值）。它不能让**一步一停**的运行与直跑相等——那需要把生成器的状态也写进日志，而那是宿主的，不是引擎的。

需要读的人因此不必再问「还有哪些例子是随机的」：`roll` 一个，且它的随机性只在恢复之后才露出来；顺序上会随切分改变的三个（`literal_value`、`sundry`，以及任何一次停在相位中间的运行）。

## 相关记录

- [../PLAN.md](../PLAN.md) §日志与续跑、§计划。
- [0004](0004-the-execution-point-is-replaceable.md)：回调同属执行点那一层。
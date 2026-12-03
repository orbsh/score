# 0006 — journal 的存储接口：先定读写语义，后选后端

**状态**：在用（2026-12-02，2026-12-03 接口落地：`Recorder` + `File` + `Silent`；okm-series 后端未做）。**日期**：2026-12-02

## 背景

journal 今天的形态是一份二进制记录（`SCRJ` + 版本号 + 指纹 + 入口值，之后一次发火一条记录），续跑读它、重放它。候选后端是 okm-series 这类时序存储——问题在于：一条 journal 的读法是**从头重放到 seq**，是全序前缀，不是按时间窗口查询；它要存的是结构化 `Value`，不是数值列。

## 裁决

**裁决 —— 先把 journal 的读写语义定成接口，后端可换；okm-series 只是候选之一，不满足判据就不接。**

### 1. 三个方法（已落地）

```rust
pub trait Recorder {
    /// 头部：版本、图的指纹、这次 run 在入口拿到的值。一次 run 一次，在第一条 entry 之前。
    fn begin(&mut self, graph: u64, inputs: &BTreeMap<String, Value>) -> Result<(), String>;
    /// 一个阶段的 entry，按发火顺序。跑起来就交，所以被杀掉时留下做过的步。
    fn save(&mut self, entries: &[Entry]) -> Result<(), String>;
    /// 存到此刻的全部；`None` 表示这个记录器什么都没留。
    fn load(&mut self) -> Result<Option<Journal>, String>;
}
```

原先写的是 `append(entry)` / `read_prefix(seq)` / `header()`——那是从引擎看过去的三个动作。落地的形状把「谁写」交给宿主（引擎只把 entry 交出来），并且 `save` 收一批而不是一条：一个阶段本来就在 `commit` 里合并（[0012](0012-a-run-is-an-instance-of-phases.md)），批就是后端的 flush 单位；单条落盘的实现里循环即可。

### 2. 判据：四条，缺一不接

- **追加写**：跑起来时逐条落，不必等跑完（这也是「崩溃可救」的前置，见下）。
- **按 seq 全序读回任一前缀**：`read_prefix(n)` 必须等于前 n 条，顺序与写入一致。
- **带指纹头与版本号**：指纹不符要能拒绝；版本号决定怎么读。
- **一条 run 一个名字**：前缀就是 key 的前缀，不需要在库里做关联查询。

### 3. 文件后端与它并列，不是旧物

今天的文件实现是 `journal::File`——`Recorder` 的一个实现：二进制（字段固定、名字按编号、记录自带长度），开跑时截断，逐批 flush。不记的宿主用 `journal::Silent`（`save` 空操作，`load` 交回 `None`），这是没有 `--journal` 时的默认。`journal::Feed` 是引擎 sink 与记录器之间的那三行胶水（把第一个失败记下来，因为 sink 不能报错）；`Journal::check(fingerprint)` 把「这份日志是不是这个程序」收在一处，命令行与宿主共用。文件与任何后端是同一层，`resume` 不认后端。

## 后果

- 时序库的强项（时间窗口、聚合、压缩）在这里大多用不上；它若同时满足全序前缀读，可以接，但不会因为「是时序库」而接。
- 接口一立，「逐条落盘」与「崩溃可救」变成同一个改动：`exec` 把 entry 交出来（回调），store 追加。那一步 PLAN 已记为未做。
- 后端的差异只体现在 append 的成本与 read_prefix 的延迟；语义（顺序、指纹、版本）由接口与测试钉住。

## 不做

- 不把 journal 变成按时间查询的东西：`seq` 是它的序，时间戳不是。
- 不为后端引入异步：今天一次 run 是同步的一趟，store 也是同步的。
- 不先实现 okm-series 后端再定接口。

## 验收

- 现在：文件实现全部测试（续跑、截断、版本号、指纹不符、`collect` 半批）继续绿。
- 接口已落地，两条新测试在 `crates/score-core/tests/engine.rs`：`a_silent_recorder_keeps_nothing`（同样的 run，entry 一条不少，记录器交回 `None`）、`a_file_recorder_keeps_the_run_and_gives_it_back`（头带指纹、逐条相同、换一个指纹被 `check` 拒）。
- 后端可换的验收仍欠一条：okm-series 实现接上之后，同一个 run 从两个后端读回来逐条相同。

## 相关记录

- [../PLAN.md](../PLAN.md) §日志与续跑、§计划。
- [0004](0004-the-execution-point-is-replaceable.md)：回调同属执行点那一层。
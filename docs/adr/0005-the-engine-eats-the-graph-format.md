# 0005 — 引擎吃二进制图，文本是外围的一个 crate

**状态**：已落地（2026-12-02；2026-12-03 入口收窄成二进制图、crate 拆分完成）。`Graph::encode` / `Graph::decode`、`score compile`、每条命令按文件头四字节认面；文本（`lexer` / `parser` / `render`）在 `score-lang`，引擎在 `score-core`。**日期**：2026-12-02

## 背景

`score-core` 曾经同时装着两件事：文本一侧（`lexer`、`parser`、`render`、`validate` 里依赖原文的措辞）与引擎一侧（`ast`、`exec`、`journal`、`ops`、`methods`、`value`）。而语言的主张是「图是本体，文本只是一个来源」（[../ideas/87-binary-graph-is-the-artifact.md](0007-positioning-and-artifact.md)）——引擎只需要图格式，文本怎么来不该是它的问题。同一个 crate 里住着两半，「不该依赖」就只是约定：`crate::parser` 随时可达，没人拦得住。

## 裁决

**裁决 —— 引擎只认二进制图格式（唯一入口 `Graph::decode(&[u8])`）；文本是引擎外面的一个 crate（`score-lang`），依赖单向：`score-lang` → `score-core`，反过来不成立。**

### 1. 分工

| 归 `score-core`（引擎） | 归 `score-lang`（文本） |
| --- | --- |
| 图的二进制解码/编码、指纹 | 词法与语法、行的分组、链与分叉的读法 |
| 两道门的**检查**（端口、类型、交界） | 行号的呈现、拒绝句里「读者写的那一行」 |
| 执行、journal、方法表 | `source` / `render`：把图写回文本 |
|  | `文本 → 二进制图`（`parse`，CLI 的 `compile` 是它的出口） |

**为什么是 crate 而不是「外围的一个函数」**：这条裁决 2026-12-03 上午收窄成「`text → bytes` 一次调用，不急着成为 crate」，下午拆分落地时就把它推翻了。理由很硬：函数住在同一个 crate 里，引擎就仍然可以对它写 `crate::parser`，「单向依赖」只剩一句注释；只有 crate 边能在编译期把这个方向钉死（`score-core` 的 `Cargo.toml` 没有 `score-lang`，写不出来就编译不过）。名字沿用 `score-lang`。

### 2. 检查留在引擎，措辞分两处

`validate` 的检查逻辑属于引擎（它检查的是图，不是文本）；它的许多句子带着行号。分法：

- 引擎的拒绝句只说图的事实：哪个节点、哪个端口、哪个类型。
- 行号是图里的**可选元数据**（`Node.line` / `Edge.line`，不进指纹）：有就带上，缺了也能跑、只是报文少一个数字。原文不进引擎——它只在 `score-lang` 的拒绝句里出现。

### 3. `source` 跟着文本走

把图写回文本是文本那一侧的另一个方向，和「文本 → 图」是同一份语法的两半。它在 `score-lang`，引擎的测试不依赖它。

### 4. 定义库（版本与位置）不在引擎里

`def` 在语言里是「本文件内的一次声明」。把定义存起来、给它版本、让多个程序引用它，是**图库**的事，不在引擎——引擎只认两样：一张图，以及它算出的指纹。

三条理由：

- **版本是时间，库是位置**，引擎不该有时间也不该有网络。`score-core` 今天零依赖、离线可测；把「第几版」塞进来，指纹与 journal 立刻变成分布式问题（同一张图在不同版本下还是不是同一个程序）。
- **接口已经够了**：图格式加指纹就是定义的全部。引用一个定义 = 把那张图搬进来，或按名字解析到一张图——不需要「链接器」这个新概念。
- **生态位**：谁存、怎么分发、怎么回滚，是图库那一侧的活（[../ideas/93-score-and-okm.md](../ideas/93-score-and-okm.md)），与 aura / effector / prism 的分工同一条——语言只做语言。

后果：跨文件复用的第一版只能是「把那张图的文本复制进来」（今天就成立）；版本化要等图库。这不阻碍把 `def` 的签名做对——那是这一条的前提，不是它的替代品。

## 后果

- 引擎的第一个消费者不再是「读一个 `.score` 文件」，而是「拿到一张图」；`score` CLI 是「文本 + 引擎」的组合体，依赖两个 crate。
- 测试基线按「这条测试需不需要一段文本」搬过一次：文本往返、语料、`source` 去了 `score-lang`；执行、检查、字节、手建图的拒绝留在引擎。
- 二进制图（`codec.rs`）：`SCRG` + 版本号 + 图本体，零依赖手写；指纹从图算、不从字节算；`node_tys` 不进字节，**唯一例外是入口的声明类型**——它不是推出来的，`exec::input_seed` 靠它拒错形状的值，不带着它入口检查会静默失效。CLI 那一侧是 `compile`（文本 → 字节）与「每条命令按首四字节认面」；`run`、`graph`、`source`、`validate`、`needs` 因此对两种输入都成立，且 `graph` 清单两面逐字相同。

## 不做

- 不把 parser 留在 `score-core` 里「先分一半」：那样引擎仍然依赖文本，等于没分。
- 不为拆分改测试的断言内容，只搬位置。
- 不做「双前端」（KDL 那条候选 [../ideas/71-kdl-surface-syntax.md](../ideas/71-kdl-surface-syntax.md)）——它若成立，是外围多一条「文本 → 二进制」的路，不是引擎多一层。
- 不做随机访问（尾部偏移表、区块目录）：读图本来就是整份读，而「程序要用到哪些名字」（`needs`）是全集问题——它扫顶层节点，再扫 `defs` 里每张体，跳过 `sigs`/`attrs`/行号省下的字节是零头。尾部目录的代价更贵：它让「只读了一半的文件」看起来合法，正与 `a_broken_file_is_refused_and_never_half_read` 的承诺相反。真要做「一份目录服务很多程序、只答接口」，形状是旁挂一份派生件（头上带图的指纹，对不上就是陈的、可重建），不是让字节可随机访问。

## 验收

**已落地**：`cargo test -p score-core` 跑 8 条（`codec` 2 + `tests/engine.rs` 6），里面没有一段 `.score` 文本、不读 `examples/`。`engine.rs` 的六条手建图盯着引擎自己的行为：发火顺序与日志编号（`seq` 从 1 起、一条 entry 一次发火）、假守卫留下的 `skipped`、入口按声明的类型拒错形状的值（并说明入口是播种、不是发火）、journal 写读往返与「跑完的 run 再续跑不再发火」、类型在交界处不合时 `validate` 与 `run` 各拒一次、以及 `record_derived` 只写表没答过的类型。语料那一侧在 `score-lang`：`every_example_round_trips_through_bytes`（全语料 parse → encode → decode：指纹相同、图逐字段相等、导出文本相同）、`the_bytes_carry_the_program_and_the_lines`、`a_broken_file_is_refused_and_never_half_read`（每个前缀都拒、坏 magic 拒、版本过新拒）；CLI 那一面是 `the_bytes_are_the_program_the_engine_reads`（两面对比、再编译字节不变、坏文件按图拒）。

拆分完成的条件，逐条对上：

- `score-core` 的测试里没有一段 `.score` 文本：图由构造器搭出来，或从字节解码出来——是。（`rg 'include_str!|examples/' crates/score-core` 为空。）
- 文本往返测试与 `source` 跟着文本走——是，都在 `score-lang`；`render` 也整个搬过去了。
- `cargo test -p score-core` 不依赖任何语料文件——是，跑它不需要 `examples/` 存在。
- 引擎里那批「文本走不到」的拒绝句各有手建图的测试盯着——引擎的入口是字节，没人替它先筛一遍。文字真正到不了的是三条，都已有测试：重名节点、边指向未知节点（名字带点的边也是这一条：查不到就是查不到）、边连到构造器（`a_graph_the_text_cannot_reach_is_still_checked`、`the_rules_a_file_cannot_break_hold_for_a_graph_from_bytes`）。另两条——一个端口又给实参又接边、体从自己的形参链出——文字也到得了（`validate` 两处都拒），同一批测试从字节那一侧也钉了。「实参里写调用」不算这一类：它没有图的形态，parser 在读的时候就拒。

## 相关记录

- [../PLAN.md](../PLAN.md) §计划。
- [0007](0007-positioning-and-artifact.md)：为什么文本只是来源，二进制图为什么是本体。
- [0001](0001-a-name-is-a-method.md)：引擎怎么回答图里的每一个名字。
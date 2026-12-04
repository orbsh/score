# ADR：这份语言与本仓的裁决

一条裁决一份文档。**裁决**是「已经决定这么做」，与 ideas 的「一条想法一份」不同：ideas 可以互相矛盾、可以只是猜想；ADR 只能有一条结论，并写清代价、不做的事与怎么验收。

设计与动机不在这里，写在 `docs/ideas/`；ADR 只引用它。

| # | 裁决 | 状态 |
| --- | --- | --- |
| [0001](0001-a-name-is-a-method.md) | 方法表：每个名字交给一叠表，语言不区分算子和工具 | 在用 |
| [0002](0002-deck-one-crate-two-hosts.md) | `score-deck`：一个 crate，两个宿主（浏览器 canvas / 原生 egui），一个 painter | 在用（lib + 两个画手 + egui 宿主；canvas 未接） |
| [0003](0003-the-executable-unit-is-a-graph.md) | 可执行单位是图，skill 退回为知识；三不变量：身份、检查、记录 | 在用（端到端等 gravity / k10r） |
| [0004](0004-the-execution-point-is-replaceable.md) | 执行点可替换；并行与分布先留口，不先实现 | 被 [0012](0012-a-run-is-an-instance-of-phases.md) 取代（两口未实现，也不再实现） |
| [0005](0005-the-engine-eats-the-graph-format.md) | 引擎只接收二进制图（唯一入口 `Graph::decode`）；`文本 → 二进制` 是外围 crate `score-lang`，依赖单向 | 在用（入口与拆分都已落地：`encode`/`decode`、`compile`、`score-lang`） |
| [0006](0006-the-journal-store-is-an-interface.md) | journal 的读写先定成接口（`Recorder`：`begin`/`save` 一批/`load`），后端可换；okm-series 是候选 | 在用（只有文件后端；JSON Lines 是同一份记录的可读形态） |
| [0007](0007-positioning-and-artifact.md) | 定位与产物：计算在节点里（能否长成通用语言是开放问题）；非对称收益；图是语义、文本是来源；本体是二进制图（编码已落地：`SCRG` + 版本 + 图，指纹从图算）；名字是 score | 在用 |
| [0008](0008-the-shape-of-the-language.md) | 语言的形状：表面、边、def（一帧一调用）、折叠忠实、容器、类型（记录不闭环）、常量、入口与批 | 在用 |
| [0009](0009-where-a-condition-lives.md) | 条件只有一种：边上的守卫（`[*]` 是可选兜底），能读图里任意节点的值，读不到就让这次投递停在边上等；挑值用 `select`，按和形状分派用 `x \|= Circle`；`when:` 与 `match` 已删 | 在用（惯用法目录已在 `crates/score-lang/tests/idioms.rs`） |
| [0010](0010-types-are-looked-up.md) | 类型是查出来的，不是解出来的：一次查询 + 单向匹配，不做合一、不做 `Ty::Fn`、不做 rank-2、不做 HKT；剩下三条手写（`lit`/`cat`/`get`）各有结构理由 | 在用 |
| [0011](0011-a-containers-mode-is-on-the-use-site.md) | 容器的模式属于使用点：容器是算子，`f` 是模板不是值；模式不做成属性，子图不做成值 | 在用（`ContainerSpec` 未实施） |
| [0012](0012-a-run-is-an-instance-of-phases.md) | 一次运行是一个实例，按阶段交出步（取步/交回/合并）；步是纯的，宿主决定串行或并行；`yield` 是算子，与 `return` 两条通道，出口仍是一个 | 部分被取代（§2 `PhaseKind`、§4 由 0014 取代） |
| [0013](0013-the-graph-is-not-a-vm-replacement.md) | 图不替代栈机：它是栈机的上一层。不做通用语言的执行后端；并行归宿主，挂起是 `Answer::Pending`，错误是值 | 在用（排除一条路线） |
| [0014](0014-a-container-is-one-step.md) | 容器是一件步：内部按需嵌套跑，元素不是帧也不是步；并行只发生在帧之间的步上；`any` 的提前收手是宿主策略 | 在用 |
| [0015](0015-a-frame-waits-it-does-not-block.md) | 帧是图上的节点：运行持有一组帧 + 调用边，`call` 不挡父帧，`claim` 从任何有就绪步的帧里取；journal 是带键的集合，续跑按键重放 | 在用（逐帧试算与两宿主对照测试 2026-12-04 落地） |
| [0016](0016-a-firing-is-not-always-a-value.md) | 一次发火不总是一条值：journal 写四种记录（`Fired`/`Park`/`Answer`/`Yield`），版本 3；`token` 由引擎铸，`key` 归宿主；终态分 `Done` 与 `Suspended` | 在用（挂起点与格式已落；`yield` 只差生产者） |

状态三档：**在用**（这么决定，可以改）、**被取代**（写清被哪一条取代）、**不做**（连裁决本身撤回）。每条 ADR 的「不做」一节列的是这一条明确排除的选项；「验收」一节是这条裁决如何被证明——已落地的给命令与测试名，未落地的写清条件。
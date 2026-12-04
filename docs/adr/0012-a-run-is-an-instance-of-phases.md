# 0012 — 一次运行是一个实例，它按阶段交出步

**状态**：部分被取代（2026-12-03）——[0014](0014-a-container-is-one-step.md) 取代了 §2 的 `PhaseKind` 与 §4（容器元素成帧）；2026-12-04 起 §1 的 `yield` 已落地，但只到帧一级（根与 `def` 的体），容器体里的 `scope` 还没有：体的记录仍被丢掉，那里的 `yield` 是一条拒绝。其余各节在用。**日期**：2026-12-03

## 背景

今天的执行面（`exec.rs`）：`run()` → `drive()` 一个 loop 跑到静止。控制状态（帧栈 `stack`、`seq`、`fires`、`sink`）是函数的局部变量，循环走到哪也不在数据里；帧 `Frame<'a>` 借了 `&Graph` 与 `&Methods`。后果三条：

- 外部拿不到步：按发火的观察面只有 journal 与 `--trace` 的 sink；
- 不能停：`resume` 是按 entry 重放整段，不是从中间态继续；体里的发火不记日志（`at_root`），所以连重放都停不进体内；
- 不能并行：`next_action` 每趟只取**一个**，容器是 `run_container` → `run_element` → 嵌套 `run_from`，一次 `map` 发火里是一整段不可打断的时间。

而「阶段」在语义上已经存在：`Frame.cursor` 的注释写着「一趟按顺序发火，早发的节点不会越过它后面的节点——这正是让环的下游看见每一转的东西」，即**一趟内每节点最多发火一次、趟内发火互不读对方的写**。缺的是把它变成接口。

两件今天做不到、这条要顺带解决的：service run（环的条件永不失败，运行没有上限）与迭代器（中间结果出不去，因为调用点只拿得到最后一个值）。

[../PLAN.md](../PLAN.md) §计划早先写下的三件难事，正是这条要回答的：趟内顺序是语义的一部分（`collect`/`zip` 的到达序、`print` 的输出序、`cursor` 的「本趟不再发火」）、守卫是运行期依赖、`Entry.seq` 是续跑依据。

## 裁决

**一次运行是一个实例（`Instance`）；执行单位是阶段（`Phase`）；一个阶段内的步互不干涉，怎么跑是宿主的事；语言只新增一个算子 `yield`，它与 `return` 走两条通道。**

### 1. 语言面：yield 是算子，通道有两条

| 事实 | 决定 |
|:--|:--|
| `yield` 的语义 | tee：入 `v: T`，出 `out: T`（原样传出），发火时另写 yield 通道一次 |
| 边规则 | 不动。`out` 仍是一个端口的一个决定（条件回臂与它并存不受影响），yield 不是边，是通道 |
| 出口 | 仍是一个：`def` 的 `-> (out: T)`；根程序的结束是「没有更多的步」，不是另一个出口 |
| 一次发火的产出 | `(Option<Yield>, Option<Return>)`；`Return` 非 None 即结束 |
| 位置 | 任意帧。`Yield { scope, value }`，scope 是 `Root`，或 `在([(调用节点, 元素下标)])` 这样一条路径 |
| 名字 | `yield` 是一个算子名，不是 `id` 加 flag（[0011](0011-a-containers-mode-is-on-the-use-site.md)：行为差异 = 名字差异） |

落地时按帧记（2026-12-04）：`yield` 是 `ops` 表里的一个算子（`v: T` → `out: T`，`apply` 是恒等），`Yield` 记录由引擎写——纯函数没有 sink 可写。`scope` 由帧的父链算出来：根帧是 `Root`，`def` 的体是 `在([(调用节点, 0)])`（容器的一件步不成帧，所以元素下标暂时恒为 0）。容器体里的 `yield` 不拒（2026-12-04 裁决）：容器仍是一件步（[0014](0014-a-container-is-one-step.md) 不动），体里那些 `yield` 攒成一批，随容器那唯一一次发火作为一条 `Yield` 记录交出，值是 list——一个元素一条记进 journal 会等于把容器拆成多件步。体的 run 不写 sink（它是被丢弃的），所以值先落在它的 `Run.yields` 上，由容器收拢。挂起仍然被拒（[0016](0016-a-firing-is-not-always-a-value.md) §9）：一个会等的步没法攒成一批。

迭代器与异步是同一对通道的两种消费：迭代器只要 `Yield`，异步只要 `Return`。`print` 是这族算子的先例——有入参、没有出端口、发火时对外说话；`yield` 说的是**一条值**。循环语法那半个问题不在这里：[retired/66](../ideas/retired/66-iteration-protocol.md) 否决的是 `for`/`break`/迭代协议，本条接手的只是「调用的中间结果出不去」。这条通道记进 journal 的形状（`Yield` 记录、`scope` 与帧 id 的分工）见 [0016](0016-a-firing-is-not-always-a-value.md)。

### 2. 执行面：步是值、结果是纯的、状态只在合并时改

```
Step      { graph, frame, node, op, args, marks }        一次发火，可发送的值，不带 &mut
Outcome   { fired, call, container, yielded, returned }  纯：只由 Step 与输入算出
Phase     { steps, kind }                                只读；每节点最多一个步
PhaseKind { All, OneOf }                                 这个阶段是「都要」还是「任一」
Instance  { 帧栈、values/stamps/backlog/consumed/fired/parked、seq、sink、阶段号 }
```

四个动作，一个阶段一轮：

| 动作 | 谁做 | 做什么 |
|:--|:--|:--|
| `begin_phase()` | 单线程 | 扫 frontier，每节点最多取一个就绪发火，标成已取，回一张只读的阶段表 |
| `claim()` | 任意 worker | 原子取号拿一个步；`None` = 全部已被取走 |
| `submit(idx, Outcome)` | 任意 worker | 结果落到自己的槽，不取锁 |
| `commit()` | 单线程 | 按顺序合并：投递（`choose_arms`/`deliver`）、压帧、消耗 `collect`/`zip` 的队列、写一批 entry、给结论 |

- **步是纯的**：只读自己的输入算值，不改状态。投递、压帧、消耗都在 `commit` 里做——这是并行安全与快照简单的同一条理由。
- **不需要 `Arc<Mutex<Instance>>`**：worker 只需要只读的阶段表 + 一个原子取号器；写回走各自的槽，合并单线程。阶段内不变量保证这件事成立：每节点最多发一次火、步只读阶段开始前的 stamps、写出互不相交（不同节点不同槽）。
- **完成检测用剩余计数**（`AtomicUsize` 递减到 0），不用「全局标记 + 每步检查」：`claim() == None` 只说明都已被取走，有的还在跑；计数为 0 才是这一阶段齐了，最后一个交回的 worker（或下一次 `commit`）接手合并。
- 结论：`PhaseStatus { yields: Vec<Yield>, returned: Option<Value>, more: bool }`。`more == false` 即结束。

**`kind`：一个阶段问的是「都要」还是「任一」。** `All`——每个步的结果都要，合并全收。`OneOf`——这些步是同一个问题的备选，第一个给出答案的步进合并，其余可以弃；`any` 是它今天唯一的来源，`select` 与异步的「任一先到」以后是同一个形状。弃得掉是因为步是纯的：步只读阶段开始的值，唯一的产出是它的 `Outcome`，所以「弃」等于不合并，没有半途写坏的状态要回滚——这条不变式在这里付利息。要不要把剩下的步跑完是宿主的策略，不是语言的语义：参考实现（串行循环）照今天全跑取或，`print` 一次不少；竞速宿主可以在第一个 `true` 之后不再取步，元素体里的 `print` 也就少了。

宿主的两种适配器（都是薄糖，契约只有一条：**一个步进，一个结果出**）：

| 适配器 | 形态 | 宿主写什么 |
|:--|:--|:--|
| 顺序 | `Instance::steps() -> impl Iterator<Item = Step>` | 一层 `for` 循环：`for step in it { step.answer(exec(&step)); }`。每个 `Step` 带自己的结果槽；迭代器在要跨阶段时合并上一个阶段，阶段边界对宿主不可见 |
| 并行 | `Instance::drive_parallel(exec, workers)` | 一个 `Executor`：吃一个 `Step`、还一个 `Outcome`。内部 `claim`/`submit`，宿主看不到阶段 |

`Executor` 是宿主提供的函数表调用点，不是第二套调度。并行适配器要求 `MethodTable: Send + Sync`（已落）——一个阶段的步可能同时在几个线程上问同一张表。

### 3. 趟内的顺序与日志编号：用「阶段号 + 表下标」代替 cursor

| 难事 | 做法 |
|:--|:--|
| `collect`/`zip` 的到达序、`print` 的输出序 | `commit` 按（阶段号，节点在表里的下标）顺序合并。**顺序的承诺只到阶段**：跨阶段有序（阶段号），同阶段内无序——阶段里的步互不读对方的写，它们的副作用谁先谁后不构成语义，测试按集合比 |
| 守卫是运行期依赖 | 守卫只读**阶段开始时**的值；守卫点到本阶段成员的步，进下一阶段（图里就能查，见 [0009](0009-where-a-condition-lives.md)） |
| `Entry.seq` 唯一 | `seq` 在 `commit` 时按同一顺序赋值——执行的物理顺序不影响它，resume 与指纹仍成立 |

**顺序不是语言行为，阶段是。** 同一程序两次跑的 journal 逐字节相同（合并顺序由阶段号与表下标定），但「今天那套扫描序」不再被保证：同阶段内的 `print` 可能换位。读到达顺序的程序（`collect`/`zip`）仍在确定之列，只是次序按表下标而不是按扫描。

**这一节排在 §4 之后，不是可以与之并行的两件事：今天的扫描不是只读的。** `next_action` 为了回答「这个节点该发出什么」，把 `map`/`fold` 的元素循环整段跑在里面——一次扫描里就是一个 `run_container`，元素子 run 还会扫自己的帧。所以「先收齐一个阶段的步、再统一执行」与今天的「扫一次、执行一次、再扫」在容器上不等价：照前者改出来，`examples/containers.score` 的 trace 里 `print(value: ys)` 从 `fold` 之后挪到了 `fold` 之前（`total (fold) -> 15` 与 `print: [1, 2, 3, 4, 5]` 互换）。等 §4 落地——容器发火等于压元素帧、元素体成为图里的步——`next_action` 才回到只读，这张表的顺序规则才成立。实施顺序因此是 §4 → §3。

`cursor` 与 `fired_in_pass` 退役：「本趟不再发火」变成「一个阶段内每节点一个步」，「要不要再来一趟」变成「`begin_phase` 还找不找得到步」。

### 4. 容器：元素体各成一帧，进同一个阶段

**这一节先做**：它也是 §3 的前提——容器在扫描里跑元素的时候，扫描不是只读的。容器发火 = 压元素帧 + `pending` 记还差几个；还要看它的元素之间问的是「都要」还是「任一」：

| 容器 | 阶段 | 为什么 |
|:--|:--|:--|
| `map` / `filter` / `sort_by` / `group_by` | `All` | 每个元素的结果都要，按下标装配 |
| `all` | `All` | 每个元素都要跑：今天 `any`/`all`/`filter` 共用一段循环，谁都不 `break`，第一个 `false` 不停 |
| `any` | `OneOf` | 任一为真即答；跑不跑完剩下的元素是宿主的策略（参考宿主照今天全跑） |
| `fold` | 链 | 第 i 个元素的 `acc` 是第 i−1 个的输出，一次只有一帧在栈上；元素之间仍串行，语义不变 |

`map` / `filter` / `any` / `all` 已按 `All` 落了：容器发火 = 置 `pending`、记下 body 与元素，元素各成一帧、一次一帧按序（容器帧始终在它下面，所以弹回来的帧总知道自己是第几个），最后一个答案回来时容器才真正发火——entry、投递、`order` 全在这一刻记账，与普通发火同一条路。journal 与改动前逐字节相同（46 个例子 45 个一致，剩下那个 `roll` 用 `rand`）。`fold` 的链与 `sort_by`/`group_by` 还没做，仍在扫描里跑。可见的变化只有 trace：元素的发火现在是步，缩进打出来；journal 仍只记根帧。

`run_element` 与嵌套 `run_from` 删除。`run_element` 与嵌套 `run_from` 删除：容器节点发火 = 压 N 帧 + `pending` 记还差几个，全部收敛后才轮到调用点。这一条是「一次 `map` 里有一段不可打断的一小时」的来源，也是它消失的地方。

### 5. 暂停、日志、service run

- 暂停点只有阶段边界。一个步是原子的：能拆的拆成步（容器就是这件事），拆不了的单个算子（`sort` 一百万的单次发火）就是一个原子步。
- 一次 `commit` 写一批 entry（每条仍是一次发火）、一次 fsync；`Entry` 增 `phase` 与 `channel`（`out` / `yield` / 两者）。崩溃 = 整个阶段重做（步是确定性的）。
- `yield` 在体内允许：scope 让宿主选择性消费，重放按 entry 去重（不落 entry 就是至少一次，宿主自查）。
- service run 落在这里：`more` 可以永远为真。`1,000,000` 次发火是解释器护栏，进 service 模式时取消或由宿主给，不做成语言语义。

## 后果

- 词汇固定：**实例 / 阶段 / 步 / 取步 / 交回 / 合并 / 结论**。不用「推进」——它说不清是取一步、跑一段还是合并，是这条裁决要消灭的模糊。
- `Frame` 去借用：图进 arena（`GraphId` 或 `Arc<Graph>`），方法表按 id 或名；`Action<'a>` 变 `Step`（值）。
- 帧栈进实例，`caller` 显式（父帧下标 + 调用节点 + marks），`run_container` 从函数变状态机。
- 旧 `run()` 变成实例上的循环包装（`begin_phase` → 本地跑完 → `commit`），行为与今天相同，现有测试照旧。
- 分布：一个步发出去 = （图 id、节点、算子、实参、marks）；图本身由二进制格式带（[0005](0005-the-engine-eats-the-graph-format.md)）。确定性留在 `commit`，工作节点只算值。

## 不做

- 不把「阶段」做成语言概念：图里没有阶段，它是执行接口。
- 不做配额语义：一个阶段取多少是宿主的 `limit`，不是语言规则。
- 不引入 `id` + flag 的表面（[0011](0011-a-containers-mode-is-on-the-use-site.md) 已否过一次）。
- 不让边跨帧：yield 是通道，不是边。
- 不并行 `fold`：那要把它改成树归约，是改语义。
- 不把 `print` 与 `yield` 合成一个算子：一个是给人看的字，一个是给宿主的值。

## 验收

- 旧接口：`cargo test` 全绿；`run()` 产出的 journal 与今天逐条相同（`seq`、节点、端口、值）。
- 阶段（§4 落地之后）：串行跑一个阶段 == 今天的一趟；两个 worker 并行取步，结果与串行相同（`values` 与 `entries` 都相同）。
- `any`：参考宿主全跑取或，值与 `print` 与今天逐条相同；`OneOf` 只取消「必须跑完所有元素才算完」，不取消「任一为真即答」。
- 顺序：`collect`/`zip` 的到达序与 `print` 的输出序在并行下不变（按阶段号 + 表下标合并）。
- `yield`：环里 `yield(v: acc)` 每轮交出一个值，scope 为 `Root`；`map` 体内 yield 的 scope 是 `在([("m", 0)])`。
- 暂停：在阶段边界暂停再恢复，最终 `values` 与一次跑完相同。
- resume：按 phase 重放，`yield` 不重复交给宿主。
- service：一个条件永不失败的环在 `more` 一直为真的情况下不报「不收敛」；护栏不再是错误来源。

## 相关记录

- [0004](0004-the-execution-point-is-replaceable.md)：执行点可替换，并行与分布先留口。
- [0005](0005-the-engine-eats-the-graph-format.md)：引擎吃二进制图——步要被发到别的机器，图就得能整张带过去。
- [0008](0008-the-shape-of-the-language.md)：就绪规则、一个端口一个决定、容器改就绪规则所以进内核。
- [0009](0009-where-a-condition-lives.md)：守卫读图里任意节点的值，读不到就停在边上等。
- [0011](0011-a-containers-mode-is-on-the-use-site.md)：行为差异写在名字上。
- [../PLAN.md](../PLAN.md) §计划：并行、分布、扩展点三条的原文。
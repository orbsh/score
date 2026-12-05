# 0016 — 一次发火不总是一条值：四种记录，两种终态

**状态**：在用（2026-12-04）。已落地：这一份定的四种记录（写、读、JSON Lines；版本 4 又加了第五种 `From`，那是分段日志的起点，归 [0006](0006-the-journal-store-is-an-interface.md) §4）、`Answer::Pending`、`Park`/`Answer` 的记录与重放、`Done`/`Suspended` 两种终态、容器体里的拒绝（等）。`yield` 已落：算子、`Yield` 记录、`scope`（根 / 调用的父链），以及容器体里的一批（体的 `yield` 攒成一条 `Yield`，值是 list，随容器的唯一一次发火出去——见 ADR-0012 §1）。**日期**：2026-12-04。 **前置**：[0001](0001-a-name-is-a-method.md) §5（挂起点）、[0006](0006-the-journal-store-is-an-interface.md)（journal 是接口）、[0012](0012-a-run-is-an-instance-of-phases.md) §1（`yield` 是算子，两条通道）、[0013](0013-the-graph-is-not-a-vm-replacement.md)（挂起是日志不是栈快照）、[0015](0015-a-frame-waits-it-does-not-block.md)（帧之间并行）。

## 背景

今天的 journal 把「一次发火」写成一条 `Entry { seq, frame, node, op, port, value }`（`exec.rs:27`）：一个端口上的一个值，发一次写一条。这个形状对两条已经裁定的机制都不够用。

[0001](0001-a-name-is-a-method.md) §5 的挂起点要的是「这一步还没有值，等一个 token 回来」。它没有端口，也没有值——硬塞进 `Entry` 只能是把 `op` 写成一串表示等待的字、`port` 留空、`value` 填 `Unit`，那是让数据说谎，而重放要按这个形状判断「这一步别再调方法」。

[0012](0012-a-run-is-an-instance-of-phases.md) §1 的 `yield` 要的是「这一步除了投递，还交出一条值」。`Yield { scope, value }` 的 `scope` 是路径（`Root`，或 `在([(调用节点, 元素下标)])`），`Entry` 的 `frame` 是全局帧 id——两者都不是对方。

两件事共用同一张表、同一个读端、同一批测试，所以不分成 v3 与 v4 两次改格式：那会连升两次版本，让每个消费者改两遍。

## 裁决

**journal 写「记录」，不写「条目」；一次发火不止一种记录（这一份定的四种）；run 的终态从一种变成两种。**

### 1. 四种记录

| 记录 | 字段 | 意思 |
|:--|:--|:--|
| `Fired` | `seq, frame, node, op, port, value` | 今天 `Entry` 的字段与含义，一个不变 |
| `Park` | `seq, frame, node, token, key, marks` | 这一步在等一个答案：没有值，没有端口 |
| `Answer` | `seq, token, value` | 答案到了，或答案是被拒绝的（§4） |
| `Yield` | `seq, frame, scope, value` | 一次发火交出去的一条值（[0012](0012-a-run-is-an-instance-of-phases.md) §1） |

`seq` 是所有记录共用一个计数：它是写下来的顺序，也是续跑的依据。版本 4 的 `From` 也在这个计数里——它的 `seq` 是那段之前最后用过的号，续跑就把它当基数。

`marks` 是这次发火**读了哪些戳**（`Action::Fire { marks }`，`exec.rs:1493`），跟着 `Park` 一起冻住。答案是晚到的：它到手之前，这一帧的别的节点照发，输入槽上的戳会动；如果在 `Answer` 到达时才重算，重放算出来的就是另一组戳，`fired` 记错一次，续跑的 run 就会多发或少发一次火。发火时读了什么，是发火时的事实，不是收答案时的事实。

### 2. token 由引擎铸，key 是宿主的

`token` 是 `u64`，取 `Park` 那条记录的 `seq`：唯一、单调、**能从日志重算**。`key` 是宿主给的不透明串（HTTP 请求号、job id、定时器的名字），引擎原样存着、从不解它——重放时宿主不在场，所以凡是判定要重新算出来的东西都必须来自引擎这一侧；宿主的 key 只供它自己对账（「我收到的那条 webhook 是哪个 token」）。

### 3. 重放是一张四行的表

| 撞到 | 动作 |
|:--|:--|
| `Fired` | 投递到端口，照今天的样子 |
| `Park` | 把这个节点标成等 `token`，**不调方法** |
| `Answer` | 把值交给等它的那个节点，这一步算发过了 |
| `Yield` | 交给 sink，不投递——没有端口可投 |

第三条是重放幂等的全部依据：一次带副作用的等待（发过一个请求、占过一个名额）在重放时不能再发一次。

### 4. 答案只有两种
5. `a_run_can_stop_to_wait_and_the_answer_finishes_it`：命令行的栈里有一个永远不当场回答的方法（`ask`，`crates/score-cli/src/wait.rs`），所以 `score run` 自己就能产出一份挂起的日志：它印 `stopped (…)` 而不是 `ok`、印 token 与 key、`--answer <token>=<value>` 收尾。

`Answer` 的值要么是一个值，要么是一次拒绝（文案进 `Run` 的错误）。**不引入第三种「超时」**：时间是宿主的政策，不是引擎的知识——宿主决定不再 resume，就是它自己的决定，引擎不需要知道墙上的钟。

### 5. 终态两种

`claim` 今天的 `Ok(None)` 是「没有可取的步」，而挂起的 run 也没有可取的步。两件事必须分开，否则一个在等答案的 run 会报告「0 steps」——那是「跑完了」的形状。

- `Done`：没有可取的步，也没有节点在等。
- `Suspended(Vec<Token>)`：没有可取的步，但有几个节点在等。

一次挂起**算一次动**（`moved` 置真）然后停：不算的话 `claim` 会在环里自旋到 10,000 圈的上限，把「在等」报成 `claim cannot settle`。

### 6. 挂起不叫 `parked`

`Frame.parked` 这个词已经被占了：它是「到达停在边上，等守卫的条件先有答案」（`exec.rs:266`，`resolve_parked`）。挂起另开一张表：`suspended: BTreeMap<u64, Suspended>`，每一项是等它的那一帧、那个节点。

### 7. 一个节点挂起，不挡别人

阶段里其余的步照发；这一帧其余的节点照发；别的帧照发。理由是已经写在这里的两条：[0015](0015-a-frame-waits-it-does-not-block.md) 让一个 `call` 不挡它的调用者，挂起没有理由比 `call` 更强；[0012](0012-a-run-is-an-instance-of-phases.md) §2 说步只读阶段开始的值、唯一的产出是它的结果，所以一个步在等，同阶段的别的步没有半途写坏的状态要回滚（该节的 `PhaseKind` 由 [0014](0014-a-container-is-one-step.md) 取代，步是纯的这半仍在用）。

### 8. 重复、未知、迟到：全拒

同一个 token 第二次答案、给一个没人等的 token、run 已经结束之后才到的答案——三种都拒绝，文案指名 token。第一个答案赢：等待是一次，答案只能有一个。

### 9. 容器体里不能等

容器是一件步（[0014](0014-a-container-is-one-step.md)）：`map` 的元素不是步也不是帧，它的体是另一次 run，而那次 run 的条目**被丢掉**（`run_element` 传的是 `&mut |_| {}`，`exec.rs:1601`）。所以体里返回 `Pending` 没有地方记，也没有地方续——落成一条错误，按运行的话说：「`map` 对 `xs[0]`：`recall` 不能在容器体里等：体不是一帧」。

这条不是「以后再说」的口气：真要让 `map` 里的方法能等，就得先让容器的体进 journal，那等于把 0014 撤回。等 `yield` 落地把体变成流时再回头看这件事，那时两件事一起重开。

## 后果

- **只在当前版本读，不读旧的**。v2 的 `Fired` 与 v3 的字节不同（多了记录种类），v3 与 v4 也不同（第五种记录与它带的字段），读端留多条路径就是多个读端；本仓没有需要养的历史文件。读到旧版本的话说「this journal is version N, and this tool reads version 4」。
- **JSON Lines 形态每条多一个 `kind`**，`op` 仍在（那是算子的名字）。
- **三个消费者要改**：`replay` 吃记录而不是条目、`--trace` 的 sink、deck 的 `Deck::entries`（它要的是 `Fired` 那一条，别的记录各有各的去处）。
- **46 例的 journal 字节会全变**（版本号与 `kind`）；这是格式变更的预期，不是缺陷。下次拿字节对照当回归时要记得这一点。
- **`Recorder::save(&[Entry])` 变成 `save(&[Record])`**：接口的方法数不变，参数换了——[0006](0006-the-journal-store-is-an-interface.md) 的三条判据（读回整份、写是接口、只有文件后端）都还成立。
- **体积**：一次挂起多两条记录（`Park` 与 `Answer`），`Fired` 不变；`Yield` 多一条一条值，与今天 `print` 的一次发火同量级。
- **落地的形状已经量过**：journal 的条目类型从 `Entry` 变成 `Record`（`Fired(Entry)` 是其中一种），`Run.entries` 仍是 `Vec<Entry>`，所以读运行结果的代码不动；动的是 sink 与 journal 的读写（`FnMut(&Record)`、`save(&[Record])`、`Journal` 四种列表或一条记录流）。容器体那条（§9）是唯一一处「拒」而不是「等」。

## 验收

已落地的七条，前六条在 `crates/score-core/tests/engine.rs` 与 `crates/score-lang/tests/smoke.rs`，第七条在 `crates/score-cli/tests/cli.rs`：

1. `a_run_that_has_to_wait_stops_instead_of_finishing`：`Run.suspended` 上看得见 token、节点与宿主的 key，值没有落地——不是「0 steps」。
2. `an_answer_is_the_firing_the_park_stood_in_for`：答案就是那次发火，值落在节点自己的槽上，run 走完，`Park` 与 `Answer` 都在记录里。
3. `a_journal_keeps_the_wait_and_its_answer_and_replaying_it_asks_nothing`：四种记录写进去读回来逐条相等；重放的 run 一次方法都没调（调用次数可数），值来自文件。
4. `answering_a_token_nothing_waits_for_is_refused`：没人等的 token 被拒，文案点名那个数。
5. `a_step_inside_a_container_body_cannot_wait`：体里的等待被拒，理由说在话里。
6. `two_waits_in_one_phase_are_answered_in_the_order_the_answers_come`：一相里两个节点同时挂起，答案倒着到，两个都对、互不影响。
7. `a_run_can_stop_to_wait_and_the_answer_finishes_it`：命令行的栈里有一个永远不当场回答的方法（`ask`，`crates/score-cli/src/wait.rs`），所以 `score run` 自己就能产出一份挂起的日志：它印 `stopped (…)` 而不是 `ok`、印 token 与 key、`--answer <token>=<value>` 收尾。

`yield` 那半边（`a_yield_leaves_the_run_and_the_value_still_flows`、`a_yield_inside_a_def_names_the_call_it_came_from`、`a_yielded_value_is_a_record_and_a_replay_puts_it_back`、`a_container_hands_its_bodys_yields_out_as_one_batch`、`a_container_that_yields_nothing_hands_nothing_out`）：值既交出去又照常往下走；`scope` 是父链；记录写读回、重放不重发；容器体里的一批是一条记录、值是 list；没 yield 过就一条也没有。

`在([(调用节点, 元素下标)])` 里的元素下标因此恒为 0：容器的体不成帧（ADR-0014 不动），一批就够了。

## 边界：场地那一半不在这里

这里的 park 说完了引擎知道的部分：一次发火不产出值、一个 token 属于引擎、日志里有 `Park` 与 `Answer`。**谁来留住那个挂起的 run、谁来收答案，是场地的事**，本 ADR 不规定。

目标形态已经定了（gravity ADR-0019：一次 turn 一次 `ctx.dispatch`，图作为摊位跑在 aura 的 realm 里）。缺的正是场地那一半：一个能留住挂起的 run 的 realm，和一个能回答它的宿主——aura 今天没有 resume 原语。ADR-0051 的临时 realm 与这件事有一处直接的张力：那个 realm 随 job 生灭、什么都不落盘，而一个挂起的 run 必须比它的 job 活得久。这条张力在场地那头裁，不在这里。

## 相关

- [0001](0001-a-name-is-a-method.md) §5：挂起点的语言面（`Answer::{Value, Pending}`、`resume_value`）。
- [0006](0006-the-journal-store-is-an-interface.md)：journal 是接口，不是一种文件。
- [0012](0012-a-run-is-an-instance-of-phases.md) §1：`yield` 是算子，两条通道。
- [0013](0013-the-graph-is-not-a-vm-replacement.md)：挂起是日志，不是栈快照。
- [0015](0015-a-frame-waits-it-does-not-block.md)：帧之间并行，挂起因此可以只挡住一个节点。
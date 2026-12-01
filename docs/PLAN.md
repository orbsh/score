# PLAN：从语法到第一个能跑的 run

设计在 [ideas/](ideas/README.md)；这个文件只管实施顺序。第一目标是一个纵向切片：`score run x.score` 能解析、校验、执行一张小图，打印结果与轨迹。不追求完整语言。

## 原则

- 先让一条端到端路径成立，再扩语言。语法与模型以 `ideas/96` 为准，实现落在真实代码里之前，文档不改。
- 每个阶段有验收命令；红了不往下走。
- 不接 schematic。它的模型是 steps + 控制边，没有端口；score 的端口图与它不是同构。第一个切片自带 runtime，等模型稳定后再决定谁承担执行（`ideas/87`）。
- 类型先只做 Int / Text / Bool / Unit。

## Phase 0 骨架

- workspace：`crates/score-core`（值、语法前端、模型、validate、执行）、`crates/score-cli`（二进制 `score`）。
- edition 2024，`unsafe_code = "forbid"`，clippy `all` 为 warn。
- 验收：`cargo test` 与 `cargo clippy --all-targets -- -D warnings` 绿（空跑）。

## Phase 1 文本 → 图

- lexer：标识符、整数、字符串、`->`、`-->`、`-[`、`]->`、`<`、`|`、`>`、`(`、`)`、`{`、`}`、`,`、`:`、`=`、`@`、算术与逻辑符号、`#` 注释。
- parser：按行分组；组状态（头，当前）；行首 `->` 接续、`-->` 从头分叉、`-[expr]->` 条件分叉；调用 = 名字 + `<in|out>` + `(args)`；`const`。
- 模型：`Node { name, op, args, out_port }`、`Edge { from, to, guard }`。
- `def`：签名加体，调用是节点（体只存一份，运行期按帧跑）。参数由实参给，或从链上按入口端口 `<p|>` 进入；签名在体之前注册，所以体能调用自己（递归）。**一个 def 只有一个出口**：以前允许声明多个并用 `<|name>` 挑，现在拒绝——要多给两样东西就装成一条 record / 一个 struct 从这个出口出去。
- 验收：`examples/*.score` 解析出的节点数、边数、端口名与预期一致（测试钉住）。

## Phase 2 validate

- 节点名唯一、算子存在、参数是合法端口且类型匹配。
- 一个端口可以有多条入边（每到一个值发一次火）；每个输入的参数与入边不能同时给。
- 条件里的裸名字必须是源节点的出口。
- 同一源端口有 `When` 时不能混用无条件边，且必须有 `[*]` 兜底。
- 验收：每条错误一个测试，措辞钉死。

## Phase 3 执行

- 值：`Int / Text / Bool / Unit`。
- 算子（v0 最小集）：`lit`、`add`、`concat`、`upper`、`len`、`print`。
- 调度：单线程工作表；节点输入齐了就发火；出口值按守卫规则投递；卡住时报告未完成的节点。
- 验收：`examples/sum.score` 跑出 `5`；`examples/branch.score` 只有一支发火；轨迹顺序稳定。

## Phase 4 CLI

- `score validate <file>`、`score graph <file>`、`score source <file>`、`score run <file>`（`--trace` 打印每个节点的值，`--in name=value` 给入口值，`--journal <path>` 写日志，`--resume <journal>` 接着跑）。
- 退出码：0 成功，1 解析/校验/执行错误。
- README 补「运行」一节。

## Phase 5 之后（不在第一切片）

- 子图的高级形态：定义在调用之后。
- 容器 `map` / `fold` / `sort_by`（按 body 算出的键稳定排序）/ `group_by`（同键出 `{key, items}`，组按键首次出现、组内保序，线性找同键——列表是策略规模，不做哈希索引）；环与 seed；记录与和类型；okm 源汇；压实。

## 算子面（裁决）

- **不按类型拆名字（已落地）**：`Ty::Union` 进类型代数——端口上写 `Text | List<Any>`，值本身带 kind，运行期按 kind 分派；成员按 `name()` 规范排序并去重（`Ty::union`），所以同一个集合换个写法还是同一个类型。`accepts` 的两条规则：声明的和接受任一成员接受的；一个和值送到只要一种类型的地方，除非那种类型接受它的每一个成员，否则拒（此处不收窄）。唯一的收窄在检查器里：`cat` 两边的实际类型相同时，输出就是那个类型（两个 `List<Int>` 接出来还是 `List<Int>`）。合并结果：`len(x: Text | List<Any>)` 取代 `len` + `count`，`cat(a, b)` 取代 `concat` + `cat`，算子面从 47 降到 45。具名和（`enum`）仍是用户面唯一**可声明**的和，`match` 只吃它。
- **守卫保留表达式语言**：`-[a < 3 && b > 0]->` 里的表达式继续存在，不改成「只接一个 Bool 值」。理由有两条：写出来更清楚；这门语言以后会扩展到更多地方，条件表达式正是那种扩展要用的面。它不是第二套语义——在声明门降级成 selector 节点。
- **罐头折叠保留**：`sum` / `count` / `join` / `sort` / `any` / `all` 在原理上都是 `fold` / `sort_by` 的特例，仍各自留名——这个面是「策略的可读面」，不是内核的最小面。
- **补算子（已落地，47 → 55）**：`not` / `and` / `or`——节点层，与表达式里的三种逻辑对齐，但**不短路**：两个入参都到才发火，`and` 左边 false 时节点干脆不发火，下游不跑（同「没被进入的臂很便宜」一条规则）；`min` / `max` / `abs`（`abs` 也做溢出检查，`i64::MIN` 报错不回绕）；文本 `trim` / `split` / `replace` / `contains`（空文本切出一片空串——片总能接回原样；空分隔符、空查找目标都是错误）；`range` 带起点与步长。
- **可选入参**（为 `range` 引入的最小机制）：`ops::optional(op)` 列出可以不接的端口，`next_action` 遇到「没有值 + 声明为可选」就跳过而不是等，`validate` 也不要求它有来源，`apply` 取默认。默认值是 `from: 0`、`step: 1`，负步长往下数，步长为 0 报错，越过 `i64` 报溢出。用可选入参而不是第二个算子名，和「一个概念一个名字」同一条理由。
- **负字面量**：实参位置接受 `-3`（`-` 加数字，那里没有表达式，减号只能是符号）。`i64::MIN` 仍无写法——它的绝对值不放进正字面量。
- **计数口径**：README 的「五十五个算子」= `ops::signature` 里除 `param` 之外的全部。`param` 是内部播种节点，`match` 不靠 `apply` 而是靠子图的节点，两者都不计。

## 已知缺口

- 环靠条件终止：回边是一条带条件的臂 `-[n < 3]->`，条件不成立那一轮就不投递；初值来自同一个端口的普通边（没有单独的 seed 节点）。回边不带条件的环被 validate 拒绝。条件永不失败的环是 service run（[92](ideas/92-streams-and-batches.md)），运行期的 100 万次发火上限只是解释器的安全网。
- resume 分两种到达：消费者已经取走的不再投递（否则会重跑一遍，环会从头开始），生产者比消费者后发火的那种还在路上，投给消费者让它再发一次火——所以**被截断的环从停下的地方接着转**，完整日志则什么也不做。兜底边（`[*]`）也在里面：它在兄弟条件都不成立时才投递，续跑时按同一判据重估（先判完一个生产者出去的所有边，再决定哪条算到了）。判定用的是日志里每个节点的最大 `seq` 加守卫求值（`run_from_journal(g, trace, seed, seq_base, done)`；`run_from` 是不带日志的旧入口，仍把 seed 全部沿边摊开）。日志**只记根帧**：def 调用的体里发多少次火都只合成一条 `op: call`，否则日志里会出现程序里不存在的节点、续跑直接被拒。
- 调用是节点：`m = double(x: n)` 造一个 `op = double` 的节点，def 体只存一份（`Graph.defs`），运行期按帧跑。签名在体之前注册，所以体里可以调用自己——递归的**机制**有了（帧各有 values/stamps/环进度，栈在堆上，超 1000 帧报「这次运行没有收敛」）。
- 导出有两条出口：`score graph` 是清单（分段、给人读、带 def 体，不保证能再解析），`score source` 是源码（37 个 example 解析回来指纹相同，测试钉住；`const` 也作为声明原样保留）。`const` 不进指纹是有意的：值改了，它被替换进字面量，图本身就变了。
- 递归能停了：任何节点可以带 `when: <Bool>`（节点自己的一根入参，不是端口），条件不成立就整轮不发火——挂在 `when: n > 1` 后面的调用在 n 到 1 之后不再展开。`select` 仍是选值（两条臂都算完），两者不是一回事。汇合点就是「一个参数的一条入边」：两路接进同一个端口，哪条臂发火它就用哪个值（[89](ideas/89-edges.md) 的 OR 汇合）。`examples/recursion.score` 是阶乘，`fact(5) = 120`。`when` 的类型在读程序时就查：`lit` 自带类型，所以 `when: a`（a 是 Int）被 validate 拒绝；只有 `get` 这类动态来源才落到运行期。
- 入口是声明：`input name: Type` 造一个没有入边的源节点，一个程序只能有一个（第二个声明在解析时报"already declares an input"）；值由 run 给（`exec::run_with` / `run --in name=value`），不给就拒绝（"is this program's input; this run gives it no value"），类型不合也拒（"is Int here, and this run gives it Text"）。它是 `ops` 表里的一行（`ins` 为空），但 `apply` 到它那里是错误——它不是一步，值只能来自 run。`score source` 把它作为声明原样导出，指纹不变；入口不是一次发火，但**日志头部带着它**（`{"version":3,"graph":…,"in":{…}}`）：续跑从头部拿入口，不再问一遍；`--in` 给的与头部不一致就拒（`the journal ran with `budget` = 2, and this resume gives 7`）——换一个入口等于换一次 run 沿用同一段历史。`version 2` 的旧日志仍读得进来（`in` 为空）。入口是静态与动态的交界：声明成 `struct` 的值按形状查（对象恰有这些字段、每个字段递归地查，`admits()`，**不设深度上限**——走的深度由声明本身决定，有上限就会悄悄停止检查），错在路径上点出来（`purchase.buyer.name` is missing / is not a field of / is Text here, and this run gives it Int）；list 在 `admits` 里逐元素递归（`xs[1]` 点出下标——`List<Int>` 以前因为 `accepts(List<Int>, List<Any>)` 为真而放行任何 list，错要到运行中才炸）；和类型进不来（标签过不了边界）；下游照旧静态：`get` 在 `Ty::Named(结构名)` 上直接给字段类型。
- 错误点出位置：解析错误带文件里的原行号（`line 4: expected `:` after `broken``）。行号不是分组下标——空行和纯注释行没有 token，被 lexer 丢掉，所以 `parse` 并行维护一份 `where_`（每个 token 组的原始 1-based 行号，`parse_lines(lines, where_, …)`），数下标会偏。`def` 体的嵌套 `parse_lines` 拿的是 `where_` 的同一段，所以体内错误报的是文件行号；体已经标过，外层不再套一层（`starts_with("line ")` 就不再标）。行号跟着节点和边走（`Node.line` / `Edge.line`，解析时按 `where_` 填，容器副本与 def 体都带着；不进指纹——挪一行不是改图）。validate 的错误也带行号（节点级统一加前缀；出边级的两条——环必须有条件、`[*]` 兜底——按边；同一端口的守卫混用按该端口第一条边），运行期失败说清节点和行（`` `big` (line 2): `add` overflows ``）。节点名和行号一起给：名字是一次 grep，而 `lit_3` 这种名字没什么可 grep 的。端口名写错时把「它有哪些端口」列出来（`ops::port_names`，容器再补上体的额外形参）——端口名错几乎总是笔误，看对的那一个比翻算子的表快。
- 续跑按日志**重放投递**，不只把值放回槽（`exec::resume`）：逐条重放每个 entry 的「落值 → 标记入参已用 → `collect` 扣批 → 沿边投递 → 从队列补位」，不重算任何节点。所以一个还压着未取走到达的槽，重放后仍然压着——打断在两次 `collect` 之间的程序能接着拿到它欠的那一批（`batch.score` 截到第 7 条：以前 `ok (0 steps)` 而少一批，现在 `[3,4]` 与整跑一致）。此前只有「值放回槽 + 只补投消费者没发火过的边」，队列随之丢失。
- 种子节点「是否还要发火」用通用判据：种子时记下它的 marks（`marks_of` 与内核同一套算法，含可选端口跳过），此后 `fired == marks` 即不再发火，有新到达才发。取代了旧的 `again` 集合——它只看得见边，看不见按名字取值（`print(value: batch)` 这类 Ref）的消费者，于是「重放算出第二批却没人打印」。
- `Frame::new` 里 `settle_seeded` 统一给种子节点记 marks，def 体帧（参数种子）也走同一条。
- 日志里的 `op` 就是节点的算子名：def 调用曾写成 `"call"`，于是**带 def 的程序全都无法续跑**（`the journal has `m` as `call`, but this graph has `double`）。修好后整跑再续跑是 0 步，截断到前两条也能接着跑完。测试钉住（`a_call_is_journaled_under_its_defs_name`）。
- 重名一律拒（以前是静默覆盖）：同名 `def`/`struct`/`enum`/`const`/步骤、同 struct 里同名字段、同 enum 里同名变体、步骤占用 def 或类型的名字、同一实参给两遍（`f(a: n, a: 2)`，含 `match` 的同变体双臂）、签名里形参写两遍、形参与出口同名、`const` 与步骤共名、同一元素同一属性两遍（`merge_attrs`）。都在解析期带行号，`struct P { a: Int, a: Text }` 也不再被读成「第二个字段赢」然后在调用点报一个看不懂的类型错。
- 守卫在 validate 里连类型一起查（`ty_of_expr`）：算术要 Int、`&&`/`||`/`!` 要 Bool、比较要同是 Int 或同是 Text，整条条件必须是 Bool；端口类型取 `known_ty` 的锐利版本（`lit` 是 Int 而不是签名上的 `Any`），动态类型（`Any`/`Record`/联合）不判、留给运行时。以前这两类是**运行期**失败且不带行号（`cannot apply Gt to Int and Text`）。条件写不全时（`-[out >]->`）报文以前是 `bad expression at None`，现在是「a condition ends early」。
- 别名不是语言的一部分：`b = a` 与 `b = a<|out>` 以前被**静默丢掉**（那一行不进图，`source` 也渲染不出来，随后在别处报 `unknown node`），现在解析期就拒并给出改法 `b = id(v: a)`。原名回值的一步是算子 `id`（`v: Any → out: Any`），这也是 def 把形参原样交出去的唯一写法。README 的算子数 56 → 57。
- 一步的形状写进文档也说进错误里：实参只能是名字或字面量，`print(value: keys(r: x))` 报 `` an argument is a name or a literal, not a call: give `keys` a node of its own (`x = keys(…))` and pass `value: x` ``；`x = n -> double` 报 `` `x = ` takes one call, not a chain ``。嵌套在这门语言里就是边——图能显示、检查、续跑的东西——所以这些不是"暂不支持"，是形状。
- 一个出口：`parse_def_header` 拒绝多出口（"declares several exits (a, b)"）和零出口（"declares no exit"）。调用点因此不需要挑端口，`<|name>` 只剩「把出口名写出来」的作用。
- 多参数 def 从链上进入时要显式写入口端口 `<p|>`。
- 两个节点改了就绪规则：`zip`（两边都有没用过的值才发火，配成对）与 `collect`（攒够 `n` 个才发一次，发出按到达顺序的 list，多出来的留给下一批）。`collect` 没有额外的缓冲字段——它数的是「本槽那个还没被用掉的值 + 该槽 backlog 里的队列」，发火时把用掉的从队列里删掉。排队有上限：一个槽 1024 个等待值（`collect` 按自己的 `n` 抬到更高），超了就报 `the producer runs ahead of its consumer` 并停止。last-wins 不做——静默丢值会把速率不匹配藏起来。
- 外层值不靠捕获：def 的参数除元素（`fold` 还有累加器）之外的，由容器调用点按名字给值（`filter(f: over, xs: xs, limit: t)`），body 里仍是普通参数节点——[84](ideas/84-folding-fidelity.md) 的「显式传参」就是这个形状。`map` 的输出类型是 `List<T>`，`T` 取 body 声明的那个输出类型（解析时写进 `node_tys`，表里只能写 `List<Any>`）；`filter` / `take` / `drop` / `reverse` / `sort` / `sort_by` 保持输入的列表类型——它们只剪裁和排序，不改变元素（这条在 `known_ty` 里按「list 进、同型 list 出」处理）。`fold` 的结果是 body 为累加器声明的输出类型（同样在解析时写 `node_tys`）；`at` 给回列表装的东西（`known_ty` 里读 `xs` 的元素类型）；`push` 的结果是「原来的元素类型 | 被推的那个值的类型」——往 `List<Int>` 上推文本得到 `List<Int | Text>`，放宽在接收端可见；从空表长出来的仍是 `List<Any>`。`to_text` / `to_int` 这类转换算子照旧按声明给类型。
- `Int` 是 i64，算术全带检查：`add` / `sub` / `mul` / `div` / `mod` / `sum` 溢出或除以零都停止运行并报出算的是什么（`add` overflows: … + …`、`div` by zero: 1 / 0），不回绕——回绕会把悄悄错了的数交给策略，而不带检查的 `+` 在 debug 里 panic、release 里回绕，同一程序两种行为。
- `lit` 的类型来自它的值（`lit(value: 5)` 是 `Int`，`lit(value: "x")` 是 `Text`），所以 `when:` 与端口类型在读程序时就查得出来；只有真动态的来源（`get`、容器回吐的 `Any`）才落到运行期才报。
- `Ty` 是 `Int` / `Text` / `Bool` / `Unit` / `List<T>` / `Record` / `Any` 加 `Named`，再加未命名和（见「算子面」）：端口上可以写 `enum` / `struct` 声明的类型名，未声明的名字被 validate 拒绝；列表带元素类型（`List<Int>`、`List<Any>`，可嵌套），元素不合就是错误。
- 静态结构与动态对象是两件事：`struct` 是静态的（指名、字段带类型、写错字段名报错、`get` 带出字段类型），`record` 是动态的（形状未知，`Ty::Record` 故意不带字段，`get` 恒为 `Any`）。动态侧算子 `put` / `keys` / `has` 只吃 `Record`，把 `struct` 值喂进去是类型错误——字典不能悄悄吞掉结构。
- 动态侧还缺：没有单独的 null 类型——外部 JSON 的 `null` 读进来就是 `unit`（`print: unit`，`input u: Unit` 接得住），所以「字段在」和「字段是 null」分得开（`has` 查前者），但 null 本身不是一个可判断的值；也没有数值/数组的统一联合类型（`serde_json::Value` 那种"一个类型装下所有动态数据"的形态），删键是 `del(r, key)`（缺键报错，和 `get` 同一口径；两者都返回新值，不改旧的），键序是 BTreeMap 的字典序。日志与 `--in` 的 JSON 读取器有界：嵌套超过 128 层拒绝（`the value nests deeper than 128 levels`，此前是栈溢出崩溃），UTF-16 代理对拼成一个字符、半对被拒（`lone surrogate in a \u escape`）；`bad number` 之类才附「文本要带引号」的提示，别的错误不附。JSON 只在边界进出：`to_json` 用日志那套编码（`Value::to_json`）把值写成文本，所以程序给出的答案能被 `--in` 与续跑读回，变体出成 `{"variant":…,"fields":{…}}` 并原样回来；进来只有 `--in` 与日志。程序里没有 `from_json`，理由就是上面缺的那个类型。
- 被 match 的值不必来自构造器：参数声明成和类型就够（`def area_of(s: Shape)` 能对 `s` 做 match，否则 visitor 写不出来）——validate 在构造器查不到时读 `known_ty`，得到 `Ty::Named(和名)` 且该名字确有枚举就用它。臂可以点任何声明在它之前的 def；体在解析期还没继承外层 `defs`，所以 `parse_lines` 多带一个 `outer`，进来就先塞进本体的 `g.defs`。
- 类型声明可以写在一行（`enum S { A { x: Int } B { y: Int } }`、`struct P { n: Text, a: Int }`）或摊成多行：`enum` 按 token 流读（`brace_body` 找配对的 `}`，变体=Ident 加可选花括号组），`struct` 一行内闭合就按该行逗号切、否则一行一字段。两种写法指纹相同，测试钉住。
- 和类型由 `match(on: s, Circle: f, Rect: g)` 消费：臂的形参必须就是变体的字段（同名同序），每个变体都要有臂，少一个 validate 就拒；臂可以是带 `[*]` 的默认臂。
- 和类型的默认臂是 `[*]: g`：它兜住没点到的变体，所以加一个变体不会打破已有的 match。默认臂**不带参数**——各变体字段不同，它看不到载荷；需要载荷的臂就是真正的臂。`match` 仍不接受类型为 `Any` 的值。
- `match` 的臂必须产出同一类型，该类型记在节点上（`Graph.node_tys`），出边按它检查，`score graph` 显示成 `.out: Text`。
- 属性只有 `@doc` / `@tag` 两个；消费方是渲染与导出（进清单与源码），不进指纹、不影响运行；自定义装饰器还没有注册机制。
- 属性目前能落的位置是声明（`def` / `enum` / `struct`）和一行里的第一个节点；字段上的属性还没有（字段没有消费方之前不加）。
- def 的体也是图，validate 现在也走它（以前只有被当成容器用的 def 才会被查，所以普通调用能带着不存在的端口过关）。体自带外层声明的 `enum` / `struct`（解析时拷进 `graph.ctors` / `graph.structs`，容器副本也拷），所以形参写成 `Line` 在体内就是真类型；每个体的 `param` 节点带自己的声明类型（`Graph.node_tys`），所以参数用错类型在体内就拒。是按内容指纹去重的，同一份体不会查两遍。
- 前端分两遍，都不可选：parse 检查"文字与已读到的声明"（形参是否存在、变体带不带这个字段、match 各臂类型是否一致、实参类型是否合端口——含字段读取）；validate 检查"装配好的图"（端口存在、条件分支必有 `[*]`、环的回边必须带条件、边上流过去的类型；一个端口可以有多条入边，每来一次发一次火）。CLI 每条命令都先跑这两遍，所以"通过"就等于"能跑"。
- CLI 的开关两种写法都支持（`--journal <p>` 与 `--journal=<p>`），不认识的开关拒掉而不是当位置参数收下（`--journal=/x` 曾被当成文件路径，日志根本没写），多出来的位置参数也拒。`crates/score-cli/tests/cli.rs` 用 `CARGO_BIN_EXE_score` 跑真二进制钉住这几条。
- 前端对废话也不 panic：`crates/score-core/tests/nonsense.rs` 拿 examples 做语料做定种子变异（改字节、删字节、截断、换位，约一万四千个变体），外加手写的畸形输入，要求 parse/validate 返回而不是 unwind；同一个文件也变异日志与 `--in` 的 JSON（那是另一个手写扫描器）。
- 没有类型推断：每个类型要么是程序写下的（端口、字段、def 签名），要么是读的时候记下的（`Graph.node_tys`、`types::known_ty`），两者都只是查表。
- okm 查询层只是想法，先不做。

## 验收总览

```
cargo test
cargo clippy --all-targets -- -D warnings
cargo run -p score-cli -- run examples/sum.score
```
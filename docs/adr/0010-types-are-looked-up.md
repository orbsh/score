# 0010 — 类型是查出来的，不是解出来的

**状态**：在用（2026-12-03）。**日期**：2026-12-03

## 背景

`T` 进算子签名（`6c8e535`）之后，表能说十一个算子的输出；`94cef09` 再把容器的体收进一句声明（`ops::body_type(op)`：这个算子的体必须交出什么），于是 `map` 也只是表里的一条（`xs: List<T> → out: List<U>`，`U` 由体绑上），`known_ty` 里只剩三段手写。这三步之后被追问过三件事：能不能把求值做成扫到不动点；能不能给表加二阶类型；`f` 是什么。论证与证据在 [ideas/107](../ideas/107-types-are-looked-up-not-solved.md)。

## 裁决

**一个节点的类型是它实参的一次查询，不是全图方程的一次求解。**

| 事项 | 裁决 | 依据 |
|:--|:--|:--|
| 求值方式 | 需求驱动的一次查询（`known_ty`），配 `node_tys` 记忆 | 引用只向上，依赖图一出场就是拓扑序，一次 DFS 即不动点 |
| 稳定判据 | 不需要「再扫一遍看结果变没变」；`depth > 4` 是有界降级 | 没有跨节点的方程要解，只有一条查询链 |
| 变量 | 一阶 `T`/`U` + 单向匹配（`bind_vars`），未绑即 `Dyn` | 被匹配的一侧是地面类型：occurs check 与 union-find 都不必要 |
| 输出的方案 | 端口类型 + 一阶变量，十二条算子全在表里 | `at: List<T> → T`、`fold: T → T`、`map: List<T> → List<U>` |
| 体的承诺 | 单独一句话（`ops::containers()` 的 `leaves`），不写成函数类型 | `f` 是 `Arg::Sub` 模板，不是值；`U` 由它和 def 头/体出口绑上 |
| 函数类型 | 不做 `Ty::Fn` | 同上：`f` 不占端口 |
| 多态阶数 | 只做 rank-1（def 的 `T` 在调用点一次绑） | rank-2 要 fresh 实例化 + 解 `Var=Var`，那是合一 |
| 高阶类型 | 不做 HKT | 唯一容器是 `List`，没有对类型构造子泛化的需求 |
| 进表的判据 | 输出是声明方案的代入实例 | 十二个满足；剩下三条不满足 |
| 剩下三条手写 | `lit`（值依赖）、`cat`（合并，且比 `widen` 细）、`get`（行类型） | 三种结构不同的缺口，不是没做完 |

## 后果

- 精确度有界：嵌套超过四层的调用类型退化成 `Dyn`；答不出来的类型就答 `Dyn`，而不是「解出来」。
- 一个算子的承诺分两处声明：端口与输出在 `ops::table()`，体交出什么在 `ops::containers()`（`body_type` 读它）。加一个容器两处都得改。
- `known_ty` 的规则顺序本身是语义：更精确的规则必须排在更粗的声明之前（`get` 在算子表之前、`lit` 在表之前）。
- 每出现一个「答案不是实参类型函数」的算子，就要在 `known_ty` 加一段——永久成本，不是过渡状态。
- 速度不是这条裁决的理由：各档量级都远小于 parse（见 107）。

## 不做

- 不做合一：不建约束集、不做 union-find、不做 occurs check、不扫到不动点。
- 不做 `Ty::Fn`、不做 rank-2 实例化、不做 HKT：`f` 不是值，容器的体用 `body_type` 一句话说完了。
- 不给 `cat` 在方案语言里加「合并」：合并是第二种运算，比箭头更深。
- 不用「会不会变慢」否决任何一档：慢不是这里的约束，语义才是。

## 验收

- 表说得出输出的算子逐条：`cargo test --test smoke the_table_says_what_an_operator_promises`（含 `push` 的 `List<Int | Text>`、`select` 的两侧并集、`map` 的 `List<U>`）。
- 体的承诺在读程序时检查：`cargo test --test smoke what_a_container_s_body_leaves_is_read_before_the_run`。
- def 的 `T` 在调用点绑、同一变量绑成两种就拒：`cargo test --test smoke a_generic_def_is_read_at_the_call_site`。
- 剩下的推导逐条：`cargo test --test smoke a_known_input_makes_the_output_known`。
- 没有 `Any` 漏进语料：`cargo test --test smoke no_value_has_an_unknown_type`。
- 「不存在」只能反向证：`rg -n 'Fn\(' crates/score-core/src` 为空；`ops::widens` 只返回 `push` 与 `select`；`Ty::Var` 只出现在 `types.rs` 与 `value.rs` 的变体定义里。

## 相关记录

- [ideas/107](../ideas/107-types-are-looked-up-not-solved.md)：合一的定义与代价、不动点的四种停法、二阶的三条轴、`f` 不是值的证据。
- [0008](0008-the-shape-of-the-language.md) §6：类型是闭合的小代数，递归类型推后。
- [ideas/57](../ideas/57-linear-compile.md)：表达式语言时期的同一条方向（不做全局合一、rank-2 推断、种类推断）。
- [0011](0011-a-containers-mode-is-on-the-use-site.md)：容器的模式为什么不能上移到被调用的体。
- [PLAN.md](../PLAN.md)：类型一节与验收行。
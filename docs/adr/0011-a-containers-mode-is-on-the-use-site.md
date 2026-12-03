# 0011 — 容器的模式属于使用点

**状态**：在用（2026-12-03）。**日期**：2026-12-03

## 背景

`map`/`filter`/`any`/`all`/`sort_by`/`group_by`/`fold` 是算子名，一个容器的静态事实——在不在名单里、体被播种几个值、体要交出什么——原先散在三处 match 里，漏一处不报错。被提出过的简化是：把「逐元素」「取键」「谓词」标在被调用的子图上（属性或标记），让容器变成「一件能把子图放进去的东西」。证据与逐条反驳在 [ideas/108](../ideas/108-a-containers-mode-is-on-the-use-site.md)。

## 裁决

**容器的模式写在算子名上（使用点），不写在被调用的体上；容器仍然是算子，不是值。**

| 事实 | 证据 |
|:--|:--|
| 模式不是体的性质 | 同一份程序里 `is_big` 同时当 `map` 的体与 `filter` 的谓词，输出 `List<Bool>` / `List<Int>` 由使用点定 |
| 子图不是值 | `f` 是 `Arg::Sub(SubGraph{…})`，挂在容器节点的实参表上：没有节点产出、没有边运它、没有名字指向它 |
| 属性不承载语义 | 属性永不成为值、不改变一次运行、不进指纹；模式决定跑什么，越界 |
| 「一个 `run` + `mode` 实参」不省事 | 输出类型与运行逻辑仍按 mode 分派，登记面不会真的缩到一个名字，还丢掉 `map`/`filter` 这两个可读的名字 |

收拢的是**登记**，不是模式的位置：`ops::containers()` 一张表装下容器的静态事实（在不在名单里、体被播种几个值、`leaves` 是体要交出的类型）。parser 的元数、`is_container`、`body_type`、`apply` 的兜底臂全部从它派生，原先「漏了 `body_type` 就悄悄回落 `Dyn`」那一类静默错误只剩一处可漏。`exec::run_container` 仍是 match——那是算法，不是事实。

## 后果

- 加一个容器是三处：`table()` 里一行端口（README 的算子数按它算，不能搬走）、`containers()` 里一行事实、`run_container` 一支算法。前两处对不上会被 `a_container_states_its_body_once` 拦；第三处漏了只在运行期显形。
- 名字面随容器面线性增长（多一种逐元素语义就多一个名字）。
- 容器的承诺分两处声明：端口与输出在 `table()`，体交出什么在 `containers()`（`body_type` 读它）。见 [0010](0010-types-are-looked-up.md)、[ideas/107](../ideas/107-types-are-looked-up-not-solved.md)。

## 不做

- 不把模式做成 `SubGraph` 上的属性或标记。
- 不把子图做成值（不做一等函数、不做「能装子图的容器值」）。
- 不做「一个 `run` 算子 + `mode` 实参」的表面。
- 不把 `run_container` 里那些跑法（收集、筛选、归约、按键排序、按键分桶）也变成数据：它们是算法，一张表装不下。
- 不把容器降成库函数（它们改就绪规则，见 [0008](0008-the-shape-of-the-language.md) §5）。

## 验收

- 一张表：`cargo test --test smoke a_container_states_its_body_once`——每个容器在 `table()` 里都有端口行；体交出的变量必须出现在自己的签名里（写成没人用的变量，那个类型就永远绑不上、静默回落 `Dyn`）；`fold` 的体多拿一个累加器；`zip` / `collect` 不在名单里。
- 额外形参由调用点绑：`cargo test --test smoke a_container_binds_the_bodys_extra_parameters`。
- 属性非语义：`cargo test --test smoke an_attribute_renders_but_stays_out_of_the_graph`。
- 一份体两种模式：`cargo test --test smoke one_body_serves_two_container_modes`——`map(f: is_big)` 得 `List<Bool>`、`filter(f: is_big)` 得 `List<Int>`，两个节点的类型注解各是各的（`graph` 清单同形：`mask  map  .out: List<Bool>`、`kept  filter  .out: List<Int>`）。

## 相关记录

- [ideas/108](../ideas/108-a-containers-mode-is-on-the-use-site.md)：四条证据、容器的四条差异轴、登记为什么能收拢。
- [0008](0008-the-shape-of-the-language.md) §5：容器改就绪规则，所以进内核。
- [0010](0010-types-are-looked-up.md)：`f` 不是值，所以容器的类型由表加 `containers()` 说，不由函数类型说。
- [ideas/106](../ideas/106-what-geometry-nodes-teach.md)：那边的字段是隐式函数，差别是有没有节点上下文。
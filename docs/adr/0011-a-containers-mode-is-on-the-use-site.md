# 0011 — 容器的模式属于使用点

**状态**：在用（2026-12-03）。**日期**：2026-12-03

## 背景

`map`/`filter`/`any`/`all`/`sort_by`/`group_by`/`fold` 现在是算子名，加一个要改六处。被提出过的简化是：把「逐元素」「取键」「谓词」标在被调用的子图上（属性或标记），让容器变成「一件能把子图放进去的东西」。证据与逐条反驳在 [ideas/108](../ideas/108-a-containers-mode-is-on-the-use-site.md)。

## 裁决

**容器的模式写在算子名上（使用点），不写在被调用的体上；容器仍然是算子，不是值。**

| 事实 | 证据 |
|:--|:--|
| 模式不是体的性质 | 同一份程序里 `is_big` 同时当 `map` 的体与 `filter` 的谓词，输出 `List<Bool>` / `List<Int>` 由使用点定 |
| 子图不是值 | `f` 是 `Arg::Sub(SubGraph{…})`，挂在容器节点的实参表上：没有节点产出、没有边运它、没有名字指向它 |
| 属性不承载语义 | 属性永不成为值、不改变一次运行、不进指纹；模式决定跑什么，越界 |
| 「一个 `run` + `mode` 实参」不省事 | 输出类型与运行逻辑仍按 mode 分派，六处不会真变一处，还丢掉 `map`/`filter` 这两个可读的名字 |

机制上值得做的是**收拢**而不是上移：一张 `ContainerSpec` 表（名字、元数、输出形状、体交出什么、运行体、是否允许额外形参）把六处登记收成一处。未实施。

## 后果

- 加一个容器仍要改六处，其中 `container_arity`、`is_container`、`body_type`、`run_container` 四处编译器不会提醒，漏了只在运行期显形。
- 名字面随容器面线性增长（多一种逐元素语义就多一个名字）。
- 容器的承诺分两处声明：端口与输出在表里，体交出什么在 `ops::body_type` 里（[0010](0010-types-are-looked-up.md)、[ideas/107](../ideas/107-types-are-looked-up-not-solved.md)）。

## 不做

- 不把模式做成 `SubGraph` 上的属性或标记。
- 不把子图做成值（不做一等函数、不做「能装子图的容器值」）。
- 不做「一个 `run` 算子 + `mode` 实参」的表面。
- 不把容器降成库函数（它们改就绪规则，见 [0008](0008-the-shape-of-the-language.md) §5）。

## 验收

- 额外形参由调用点绑：`cargo test --test smoke a_container_binds_the_bodys_extra_parameters`。
- 属性非语义：`cargo test --test smoke an_attribute_renders_but_stays_out_of_the_graph`。
- 一份体两种模式：`cargo test --test smoke one_body_serves_two_container_modes`——`map(f: is_big)` 得 `List<Bool>`、`filter(f: is_big)` 得 `List<Int>`，两个节点的类型注解各是各的（`graph` 清单同形：`mask  map  .out: List<Bool>`、`kept  filter  .out: List<Int>`）。

## 相关记录

- [ideas/108](../ideas/108-a-containers-mode-is-on-the-use-site.md)：四条证据、容器的四条差异轴、`ContainerSpec` 的收拢方向。
- [0008](0008-the-shape-of-the-language.md) §5：容器改就绪规则，所以进内核。
- [0010](0010-types-are-looked-up.md)：`f` 不是值，所以 `map` 的类型推导留在查表里。
- [ideas/106](../ideas/106-what-geometry-nodes-teach.md)：那边的字段是隐式函数，差别是有没有节点上下文。
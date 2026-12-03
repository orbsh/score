# 容器的模式属于使用点，不属于被调用的体

**状态**：在用（判断已裁，见 [ADR-0011](../adr/0011-a-containers-mode-is-on-the-use-site.md)）

**一句话**：`map`/`filter`/`sort_by` 这些是算子名，是**使用点**的属性；被调用的 def 只是一个模板，同一个 def 能同时当一个容器的体和另一个容器的谓词，输出类型由使用点决定。

**动机**：一个自然的简化是把「逐元素」「取键」「谓词」标在被调用的子图上（一个属性或一个标记），于是容器就变成「一件能把子图放进去的东西」，而 `map`、`filter` 这些名字可以收起来。这个想法有两条具体的落点：标在 `SubGraph` 上，或者把模式做成一个节点上的实参（`run(f: inc, mode: per_element, xs: xs)`）。两条都不成立，理由不是口味。

**形态**：

第一条证据是同一份程序里 `is_big` 同时当两件事：

```
def is_big(x: Int) -> (out: Bool) {
  lim = lit(value: 2)
  out = gt(a: x, b: lim)
}

xs = range(n: 5)
mask = map(f: is_big, xs: xs)
kept = filter(f: is_big, xs: xs)
print(value: mask)
print(value: kept)
```

`score graph` 的两行是 `mask  map  .out: List<Bool>` 与 `kept  filter  .out: List<Int>`；`score run` 印 `[false, false, false, true, true]` 与 `[3, 4]`。同一份体、两种模式、两个输出类型。模式不是体的性质，否则这个程序写不出来——而这正是「谓词本身就是回 Bool 的函数」这条设计想要的用法。

第二条证据是子图不是值。`f` 在 AST 里是 `Arg::Sub(SubGraph { def, graph, inputs, output })`，挂在容器节点自己的实参表上（`examples/capture.score` 的清单：`moved  map  .out: List<Int>  (by=@limit, f=@shifted, xs=@xs)`）。它不是由某个节点产出的、没有边运它（边只运 `Value`）、没有名字指向它、不能存进变量、不能由 `select` 选。所谓「能装子图的容器」不存在，也不缺：容器节点本身就装着它，只是它装的是代码的拷贝，不是值。

第三条是属性在这门语言里已经有定义：编译期标签，永不成为值、不改变一次运行、因此不进指纹（会改变行为的属性必须进指纹；见 [PLAN](../PLAN.md) 的语言表面一节与 `an_attribute_renders_but_stays_out_of_the_graph`）。模式决定「跑什么、跑几遍」，把语义塞进属性要么先把那条定义推翻，要么得到一个名不副实的东西。

第四条是容器的差异本来就有四条轴，把它们列出来就能看出「一个名字 + 一个模式参数」并不比现在简单：

| 算子 | 体吃几个值 | 输出是什么 | 怎么合并 | 额外形参 |
|:--|:--|:--|:--|:--|
| `map` | 1 | `List<U>`（表里写 `List<U>`，`body_type` 说体交出 `U`） | 收集 | 有（`container_extras`） |
| `filter` | 1 | `List<T>`（元素） | 谓词为真才留 | 有 |
| `any` / `all` | 1 | `Bool` | 谓词全称/存在 | 有 |
| `sort_by` | 1 | `List<T>` | 按键稳定排序 | 有 |
| `group_by` | 1 | `Record{key, items}` | 按键分桶 | 有 |
| `fold` | 2 | `T`（累加器） | 串 | 有 |
| `zip` / `collect` | 无体 | — | 改就绪规则 | 无 |

所以「模式做成数据」能收的是**机制**，不是表面：`ops::containers()` 一张表装下每个容器的静态事实——在不在名单里、元数（体被播种几个值）、`leaves`（体要交出什么）；`parser` 的元数、`is_container`、`body_type`、`apply` 的兜底臂都从它派生。没被收进去的只有 `run_container` 的跑法：收集、筛选、归约、按键排序、按键分桶是算法，不是事实。这改的是登记面，不是语言表面。

**代价**：

- 每加一个容器现在是三处：`table()` 的端口行、`containers()` 的一行事实、`run_container` 的一支算法。前两处对不上会被 `a_container_states_its_body_once` 拦，第三处漏了只在运行期显形。
- 容器的承诺分两处说：端口与输出在表里，体交出什么在 `ops::containers()` 里（见 [107](107-types-are-looked-up-not-solved.md)）。
- 模式与名字绑死意味着「一个新的逐元素语义」就得多一个算子名；名字面会随容器面线性长。

**冲突**：[ADR-0008](../adr/0008-the-shape-of-the-language.md) §5（容器改就绪规则，所以进内核）——那条定的是「进不进内核」，这条补的是「模式能不能上移到体」，两者不冲突但容易被读成一句；[106 几何节点](106-what-geometry-nodes-teach.md) 的字段（field）看起来像反例：它在「某个节点上下文」里按元素求值——差别是那边的上下文是隐式的、同一棵字段子树接两处可以给出不同结果，这里的体是显式挂在节点上的模板，两处各自一份拷贝。

**若改掉会动到**：`ops.rs` 的 `is_container`/`container_arity`、`parser` 的 `container_extras` 与 `subgraph_from`、`exec::run_container`、`ast::SubGraph` 的字段、`types::known_ty` 的 `map` 一段，以及所有用过容器的 example。
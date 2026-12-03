# 想法目录：一份文档一个想法

裁决（已经决定这么做）在 [../adr/](../adr/README.md)；这里没有「方案」，只有想法。每条想法一份文档，可以互相矛盾，也可以和已实现的东西矛盾。不采用的想法移到 [retired/](retired/README.md)，不留在主目录里。

## 规则

- **一条想法一份文档**。不合并、不归并成「结论」。文档之间冲突是常态，冲突在双方文档里各自登记，不设裁判。
- **状态四档**：`在用`（当前草案里这么写，随时能改）、`候选`（还没定的另一个做法）、`未定`（要什么还没想清）、`不采用`（已归档，头部「结局」行写为什么）。
- **不采用的方案归档，不删除**。文件移到 `retired/`，头部加一行「结局」说明为什么不用；在主目录里它就等于不存在。保留作参考但已不描述当前语义的文档，也写「结局」，标明还剩哪一部分适用。
- **没有终态**。写进 `在用` 的意思只是「现在这么写」，不是「已经定了」。改一条想法只需要改那一条文档，不需要全局保持一致。
- **不写否决理由，只写代价**。代价是「这么做的开销在哪」，不是「所以不该这么做」；同一条代价在另一份文档里可以是优点。
- **示例按写作时的表面书写**。当前表面只在 [语法总表](../reference/syntax.md) 里冻结；想法文档里的片段只说明那一条想法，不与总表同步更新。
- **允许空**。想法可以先只有一句话和一句动机，形态以后再补；空着比填一个假的定论好。

## 模板

```
# 一句话标题（想法本身，不是话题）

**状态**：在用 / 候选 / 未定 / 不采用
**结局**：不采用 / 参考——为什么（只有归档与保留文档写这一行）
**一句话**：
**动机**：
**形态**：
**代价**：
**冲突**：指向冲突的那份文档，说明冲突在哪
**若改掉会动到**：哪些文档、哪些语法/机制跟着变
```

## 当前设计：图语言

语义是一张二进制图：节点是操作，边是数据，run 是日志。

- [82 图是语义，文本是它的表示](82-graph-is-the-semantics.md)
- [87 二进制图是本体](87-binary-graph-is-the-artifact.md)
- [83 子图即函数：签名、内联、没有调用栈](83-subgraph-is-a-function.md)
- [84 折叠忠实：子图内部不得连到外部](84-folding-fidelity.md)
- [88 容器与 combine：实例化的两个参数](88-containers-and-joins.md)
- [89 边：端口到端口，一个值一次投递](89-edges.md)
- [90 类型：标量、数组、记录与和](90-types.md)
- [91 常量与配置：常量节点，覆盖在 run 创建时](91-constants-and-config.md)
- [92 流与批：入口声明类型，不引入流原语](92-streams-and-batches.md)
- [93 score 与 okm：查询语言与内置存储](93-score-and-okm.md)
- [94 价值主张：AI 让写代码变便宜之后，编排层才是缺口](94-value-proposition.md)
- [95 性能与耐久：导线很便宜，日志才是地板](95-performance-and-durability.md)
- [96 语法 v0：连线为主体](96-syntax-v0.md)
- [97 嵌入式规则：与 Lua 比](97-embedded-rules-vs-lua.md)
- [98 eBPF 与流图：机制在核里，策略在图里](98-ebpf-and-flowgraphs.md)
- [99 精确映射到汇编：能，但这不推出「更快」](99-compiling-to-assembly.md)
- [85 图的线性化：顺序、跳转与可挂起帧](85-graph-linearization.md)
- [73 不是通用语言，是协调语言](73-not-general-purpose.md)
- [74 非对称收益：砍能力面，换每次操作](74-asymmetric-payoff.md)（判断「砍什么」的尺子）
- [86 定名：score](86-name-score.md)
- [101 一步走出图：`invoke` 与宿主接缝](101-a-step-out-of-the-graph.md)
- [103 Reflow 对照：图是产品的运行时，不是语言](103-reflow-and-the-graph-as-a-runtime.md)
- [102 skill 是固态的，世界是液态的](102-skills-are-solid-the-world-is-liquid.md)
- [104 deck：轨道给空间，transport 给时间，键盘同时管两者](104-deck-tracks-and-the-keyboard.md)

候选： [100 条件是一次依赖：保护条件可以读运行期的值](100-a-guard-is-a-dependency.md) · [71 KDL 当图的文本前端](71-kdl-surface-syntax.md) · [78 宿主是游戏逻辑扩展](78-game-logic-extension.md) · [72 名字：ψ（旧名）](72-name-psi.md)

## 保留参考

这些文档不再描述当前语义，但其中一部分仍然成立；行首「结局」写明剩下的是哪一部分。

- [31 类型是形状加标签](31-tags-not-trees.md) — 端口类型的模型
- [37 无 null，错误即值](37-option-result.md) — 容器上下文的取值形态
- [41 Json 是边界上的普通 enum](41-json-boundary.md) — 边上传的值
- [42 Path 是段序列](42-path-segments.md) — 谓词里的字段访问
- [63 不可变值语义](63-value-semantics.md) — 扇出与并行的前提
- [56 层级 arena 与区域回收](56-hierarchical-arena.md) — 执行器的值内存
- [57 线性多遍，无不动点](57-linear-compile.md) — validate 与内联
- [51 产物是标准 wasm 模块](51-standard-wasm.md) — 若执行器编译谓词或图
- [62 边界只有字节](62-byte-boundary.md) — 宿主边界
- [76 流畅性优先于简洁](76-fluency-over-terseness.md) — 图的文本前端与渲染
- [77 自建字节码 VM](77-bytecode-vm.md) / [79 寄存器式与批量操作码](79-batch-opcodes.md) — 谓词求值器的候选

## 归档

- [retired/](retired/README.md)：50 份表达式语言时期的想法，按族写了为什么不用（表达式表面、声明与模块、类型的机制、数据、后端与编译、宿主与运行时、表面语法）。

## 参考件

- [语法总表](../reference/syntax.md)：纯表格与示例，不承载判断。现在只覆盖边谓词的表达式；整程序的表面（图的文本）未定。
- [拆分前的长文](../design.md)：`docs/design.md`，历史快照，与新文档冲突时以本目录为准。
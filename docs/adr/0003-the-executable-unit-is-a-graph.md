# 0003 — 可执行单位是图，skill 是知识

**状态**：在用（2026-12-02）。机制侧已在（指纹、两道门、journal），端到端未跑通（等 gravity 与 k10r）。**日期**：2026-12-02

立论在 [../ideas/102-skills-are-solid-the-world-is-liquid.md](../ideas/102-skills-are-solid-the-world-is-liquid.md)；与 Reflow 那一格的对照在 [../ideas/103-reflow-and-the-graph-as-a-runtime.md](../ideas/103-reflow-and-the-graph-as-a-runtime.md)。规范写法收在 wiki `graph-memory.md` §skill 没有接口，图有。

## 背景

生成变便宜之后，程序的生命周期从「写一次、维护、复用」变成「这一轮写、这一轮跑、下一轮重写」。按后一种用法，一整块的 skill（描述、步骤与代码糊在一起）有三条代价：

- **没有接口**：复用只能整段复制，复制之后各自漂移——冗余与耦合是「无接口」的结果，不是纪律不够。
- **没有类型**：名字拼错、参数形状不对，要等运行时才出现，而副作用已经发生。
- **没有身份**：两轮写出的「同一件事」不可指认，日志对不上程序。

## 裁决

**裁决 —— 可执行单位是图，不是 skill。skill 退回为「人给模型的知识」。**

三条不变量，每条都落在已有机制上，不是要新建的东西：

1. **身份**：图是值，带内容指纹；日志头带指纹，续跑先核对「这份日志是不是这个程序跑出来的」。
2. **检查**：两道门（parse、validate）在跑之前把端口、守卫两侧的类型、def 与体的交界都否掉。它与「什么时候写」无关，是每次写都要过的东西。
3. **记录**：journal 一趟一行，续跑靠 seq 前缀。可暂停、可回放、可换机器接着走，全落在这一份日志上。

外部世界的形态不提前写好：它归 booth，由 k10r 在运行期以液态 skill 导出。所以分工是——score 管语言与那三条不变量，aura 管图在哪里跑，effector 管场的执行者，booth/k10r 管世界在运行期出现，gravity 管这一轮写什么，prism 管连接面。

## 后果

- **每轮检查必须比生成便宜一个量级以上**：否则「现写」就是赌博。今天 parse + validate 是微秒级，这个余量要守住。
- **错误分布变了**：语义错少了，拼写、端口、类型错多了。所以拒绝的措辞是一等公民——带节点、带行号，说清「它只有这些端口」「它有哪些字段」。
- **生成物没有测试**：排练比测试重要——同一张图跑一遍样例、日志可回放、错在哪一行能指出来。
- **「这一轮写什么」不在 score 里**：那是 gravity 的复杂度，语言只负责让判断的结果可检。

## 不做

- 不把 skill 目录当执行单位，也不做「把目录里的 skill 编成图」的转换器：目录是分发形态，不是能力模型。
- 不做提前编好的组件目录（Reflow 那条路：88 个服务 codegen 成 6700 个 actor 模板）——世界在运行期出现，构建期不登记。
- 不做 DAG：图带环，回边由条件结束，这是语言的一部分（[../ideas/89-edges.md](0008-the-shape-of-the-language.md)）。

## 验收

- 机制侧：指纹（内容与布局分开）、两道门（`validate` 的全部拒绝句都有测试）、journal（续跑、截断、版本号、指纹不符）——今天全绿。
- 端到端：一轮由 gravity 生成、被两道门检查、跑完留日志、可在 deck 里回放——未跑通，等 gravity 与 k10r。

## 相关记录

- [../ideas/102-skills-are-solid-the-world-is-liquid.md](../ideas/102-skills-are-solid-the-world-is-liquid.md)：动机与三条不变量的展开。
- [../ideas/103-reflow-and-the-graph-as-a-runtime.md](../ideas/103-reflow-and-the-graph-as-a-runtime.md)：同一格里的另一种做法（构建期目录、DAG、并发调度）。
- [0001](0001-a-name-is-a-method.md)：世界在语言之外，所以从图里出去只有一步（`invoke`）。
- [0002](0002-deck-one-crate-two-hosts.md)：那张图被看的地方。
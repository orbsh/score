# 0005 — 引擎吃图格式，文本前端叫 score-lang

**状态**：在用（2026-12-02）。未拆分，代码仍在 `score-core` 一处。**日期**：2026-12-02

## 背景

`score-core` 今天同时装着两件事：文本一侧（`lexer`、`parser`、`validate` 里依赖原文的措辞）与引擎一侧（`ast`、`exec`、`journal`、`ops`、`methods`、`value`）。而语言的主张是「图是本体，文本只是一个来源」（[../ideas/87-binary-graph-is-the-artifact.md](../ideas/87-binary-graph-is-the-artifact.md)）——引擎只需要图格式，文本怎么来不该是它的问题。

## 裁决

**裁决 —— 引擎只认图格式；「文本 → 图」是外部工具，叫 `score-lang`。依赖单向：`score-lang` → `score-core`，反过来不成立。**

### 1. 分工

| 归 `score-core`（引擎） | 归 `score-lang`（前端） |
| --- | --- |
| 图（节点、边、端口、守卫）、指纹 | 词法与语法、行的分组、链与分叉的读法 |
| 两道门的**检查**（端口、类型、交界） | 拒绝句里「读者写的那一行」与行号 |
| 执行、journal、方法表 | `source` / `render`：把图写回文本 |

### 2. 检查留在引擎，措辞分两处

`validate` 的检查逻辑属于引擎（它检查的是图，不是文本）；但今天它的许多句子引用原文与行号。拆分后：

- 引擎的拒绝句只说图的事实：哪个节点、哪个端口、哪个类型。
- 行号与原文由前端补——`Node.line` / `Edge.line` 已经是「不属于指纹的出处信息」，拆分后它们作为**可选元数据**留在图里，引擎不依赖它（缺了也能跑，只是报文少一个数字）。

### 3. `source` 跟着前端走

把图写回文本是前端的另一个方向，和「文本 → 图」是同一份语法的两半。它不该在引擎里，也不该被引擎的测试依赖。

## 后果

- 引擎的第一个消费者不再是「读一个 `.score` 文件」，而是「拿到一张图」；`score` CLI 变成「前端 + 引擎」的组合体。
- 现在的测试基线会有一次搬家：文本往返的测试跟前端走，执行与检查的测试留在引擎。搬的时候按「这条测试需不需要一段文本」切，不按文件切。
- 二进制图格式还没有实现；拆分不依赖它——`ast::Graph` 就是今天的事实格式，拆的是**谁有权读文本**。

## 不做

- 不把 parser 留在 `score-core` 里「先分一半」：那样引擎仍然依赖文本，等于没分。
- 不为拆分改测试的断言内容，只搬位置。
- 不做「双前端」（KDL 那条候选 [../ideas/71-kdl-surface-syntax.md](../ideas/71-kdl-surface-syntax.md)）——它若成立，会是第二个 `score-lang`，不是引擎的事。

## 验收

未拆分。拆分完成的条件：

- `score-core` 的测试里没有一段 `.score` 文本（图由构造器搭出来）。
- `score-lang` 持有全部文本往返测试与 `source`。
- `cargo test -p score-core` 与 `cargo test -p score-lang` 各跑各的，互不依赖对方的语料。

## 相关记录

- [../PLAN.md](../PLAN.md) §计划。
- [../ideas/87-binary-graph-is-the-artifact.md](../ideas/87-binary-graph-is-the-artifact.md)：为什么文本只是来源。
- [0001](0001-a-name-is-a-method.md)：引擎怎么回答图里的每一个名字。
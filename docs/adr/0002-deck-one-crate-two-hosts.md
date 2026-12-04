# 0002 — deck：一个 crate，两个宿主，一个 painter

**状态**：在用（2026-12-03）。已落地：`score-deck` 的 lib（分层布局、两个游标、命令序列、表视图）与两个画手（`Record` 给测试、SVG 给无显示环境），egui 窗口宿主（`--features egui`，二进制 `deck`）已接。浏览器 canvas 宿主未接。**日期**：2026-12-02

形态、判据与代价的讨论在 [../ideas/104-deck-tracks-and-the-keyboard.md](../ideas/104-deck-tracks-and-the-keyboard.md)。

## 背景

图今天只能被读成文本（`source` 与 `graph` 两份清单），运行时只有逐行的 `--trace`。要看「这一趟到底怎么走的」，得在脑子里把清单展开成一张图、再走一遍。三件事今天做不到：回放一份日志、在图上单步、盯着正在跑的图看。

两个宿主都要：prism 的对话流里要一格（看 gravity 执行的那一步），本地调参要一个窗口（不必起服务器、不必开浏览器）。

## 裁决

**裁决 —— `score-deck` 是一个独立 crate：lib 只算位置与状态、不认窗口也不认 DOM；两个宿主各用一个 painter 实现。**

### 1. 一个 painter，四种画法

lib 只认矩形、线、弧、文字。两个实现：浏览器的 `<canvas>`（`wasm-bindgen` + `web-sys`，文字走 `fillText`）与原生窗口（`egui` / `eframe`，它的 `Painter` 正好是这四样）。布局、transport、焦点与命令四处代码共用，测试也共用。

### 2. 输入只有两样

一份图（节点、边、端口）与一段日志（每趟一行）。原生从文件读，浏览器从 WS 收；日志的读器就是 `journal`，与 `score --journal` 同一个。**deck 不认执行者**：谁跑的图不重要，重要的是它产出这两样。所以 gravity 那一步要能在这里看，前提是它也是 score 图，或者产出同样形状的日志。

### 3. 布局是纯函数

`(Graph, &[Entry]) -> 泳道与块的矩形`。纵向分层、横轴发火序号；回边不参与分层，画成绕行的弧（`validate` 已经能指出哪条边闭合了环）。不碰 I/O，所以 native 的 `cargo test` 直接断言位置，不开浏览器；浏览器那一层只做「把矩形画出来、把按键翻成命令」。

### 4. 两个游标，不是一个焦点

空间游标（选中的节点/边）与时间游标（playhead 停在某个 `seq`）是两件事，快捷键各管一件。压成一个焦点，「选中了节点」与「看到了第几次发火」就分不开。

### 5. 全键盘

`/` 出搜索框，输入名字过滤节点与边，图缩放到刚好装下匹配项，不匹配的暗淡；`Tab` / `Alt+j` `Alt+k` 切换，回车落定。选中后改名、改属性、改参数、改边两端；`n` / `e` 新建节点/边，建边时同样用过滤选目标（端口优先，不是节点优先）。

### 6. 编辑不绕开两道门

每次编辑产出的图要么过 `validate`，要么当场把拒绝句显示出来（措辞与 CLI 一模一样）。undo 靠值：图是值、有指纹，撤销就是留住上一个值。编辑能落回文本：`source` 给差分，review 与 git 不必换工具。

### 7. 两种暗

搜索过滤的暗 = 不匹配；运行态的暗 = 还没值（`waiting`）或永远不会有（`skipped`）。后两个字段 `Run` 里已有，不另算。

### 8. 两块屏：轨道与表

同一份日志两种视图。轨道图看得见形状（谁先发火、哪个值跨了哪几道泳道），看不出值；表视图回答「某个 `seq` 上这个列表到底是什么」——行是元素或节点、列是端口或 `seq`，与轨道图切换。数据不用新的：`Entry{seq, node, port, value}` 够拼一张表。

这一条借自几何节点的电子表格编辑器（[../ideas/106-what-geometry-nodes-teach.md](../ideas/106-what-geometry-nodes-teach.md) §借二，用户裁定同意）：容器体内的发火不进日志这条边界会被表视图显形，那是它该显形的地方。

## 后果

- **工作区第一次有依赖树**：`egui`/`eframe` 与 `wasm-bindgen`/`web-sys` 都进 `score-deck`，两套 optional、按目标与 feature 选。`score-core` / `score-cli` 的 `cargo test` 仍然不联网；变的是 `--workspace` 那一层。零依赖是语言与执行器的性质，不是查看器的性质。
- **像素快照不可靠**：canvas 用系统字体、egui 自带字体，两边画出来不一样。断言只落在布局矩形与命令序列上，截图只当人看的参考。
- **实时跟随要等一条 API**：日志现在是跑完一次写的；`exec` 要把 `trace: bool` 换成「每发一次火就交出 entry」的回调（PLAN 已记未做）。在那之前 deck 只回放。

## 不做

- 不做独立的桌面应用：没有自己的窗口、菜单与文件，输入只有那两样。
- 不套 egui-wasm 进浏览器：它要接管事件循环与画布所有权，而 prism 里这一格只是众多 DOM 元素之一。
- 不自带字体光栅化：文字交给宿主。
- 不把布局写进 JS：布局是 Rust 纯函数，两个宿主共用。

## 验收

- 布局：`crates/score-deck/tests/deck.rs` 的 `layers_are_who_feeds_whom_and_columns_are_the_log`（五块分三层、横轴与日志同序、无回边）与 `a_ring_is_one_arc_and_does_not_take_part_in_layering`（回边不进分层、`acc` 发五次、出口在它之后）。
- 命令：`search_cycles_then_commit_selects`、`search_matches_edges_by_their_two_ends`（`/` → 输入 → `Tab` → 回车）、`a_rename_is_checked_and_undo_brings_the_old_value_back`、`an_edit_the_checker_refuses_leaves_the_graph_alone`、`an_edge_can_be_re_pointed_and_the_old_value_is_kept_for_undo`（改名与改边的落法同一条路：先 `validate`，拒绝则不动，撤销靠留住上一个值）。
- 画：`drawing_has_one_shape_per_thing_it_says_it_draws`（每条泳道、每块、每条线各一个形状，环正好一条弧）与 `the_svg_host_draws_the_same_picture_without_a_window`（同一份 `draw` 走进 SVG；无显示环境也能看）。
- 边界：GUI 依赖是 optional——`cargo tree -p score-core -e normal | rg eframe` 与 `-p score-cli` 都是空；`cargo test -p score-core -p score-cli` 不编译 eframe；`--workspace` 那层才带 `--features egui`。

未做的三件，都在这一条里写着而不假装有：浏览器 canvas 宿主；用 `n`/`e` 从搜索框新建节点与新建边（今天只做了改名与改边两端，端口优先级的那一半没做）；实时跟随（等 `exec` 把 `trace: bool` 换成每次发火交出一条 entry 的回调）。

## 相关记录

- [../ideas/104-deck-tracks-and-the-keyboard.md](../ideas/104-deck-tracks-and-the-keyboard.md)：形态、三条判据（全键盘达成率、编辑操作密度、无名字时的定位成本）与代价。
- [0003](0003-the-executable-unit-is-a-graph.md)：deck 看的那张图是什么。
- [../PLAN.md](../PLAN.md) §计划：trace 回调是实时跟随的前置。
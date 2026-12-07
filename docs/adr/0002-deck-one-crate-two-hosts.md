# 0002 — deck：一个 crate，两个宿主，一个 painter

**状态**：在用（2026-12-03）。已落地：`score-deck` 的 lib（铁路图布局、两个游标、命令序列、表视图）与两个画手（`Record` 给测试、SVG 给无显示环境）、egui 窗口宿主（`--features egui`，二进制 `deck`）、浏览器 canvas 宿主（`score-deck-wasm` 的导出 + `web/deck.html`，见 §1）、`n`/`e`（§5：建边时过滤的是端口）。§6 在 2026-12-05 改成「落地 + 注记」。**日期**：2026-12-02

形态、判据与代价的讨论在 [../ideas/104-deck-tracks-and-the-keyboard.md](../ideas/104-deck-tracks-and-the-keyboard.md)。

## 背景

图今天只能被读成文本（`source` 与 `graph` 两份清单），运行时只有逐行的 `--trace`。要看「这一趟到底怎么走的」，得在脑子里把清单展开成一张图、再走一遍。三件事今天做不到：回放一份日志、在图上单步、盯着正在跑的图看。

两个宿主都要：prism 的对话流里要一格（看 gravity 执行的那一步），本地调参要一个窗口（不必起服务器、不必开浏览器）。

## 裁决

**裁决 —— `score-deck` 是一个独立 crate：lib 只算位置与状态、不认窗口也不认 DOM；两个宿主各用一个 painter 实现。**

### 1. 一个 painter，四种画法

lib 只认矩形、线、弧、文字。两个实现：浏览器的 `<canvas>`（`fillText` 与 2D context）与原生窗口（`egui` / `eframe`，它的 `Painter` 正好是这四样）。布局、transport、焦点与命令四处代码共用，测试也共用。

浏览器那一半不用 `wasm-bindgen`：图和日志本来就是二进制的（`Graph::decode`、`journal::read`），页面只要能拿到一块字节、能按一个固定布局把它读成四种图元就够。所以画面以一条扁平缓冲区过界——两个 `f32` 是布局要的尺寸，之后每条命令一个字节的 kind，`score-deck` 的 `host_canvas` 负责编码，`crates/score-deck-wasm` 只负责导出（`deck_in` / `deck_open` / `deck_render` / `deck_len` / `deck_tail` / `deck_press` / `deck_cycle_layout` / `deck_table`），`web/deck.js` 只负责画与转发按键。编码是纯函数，所以原生 `cargo test` 就能断言「页面收到的图元与 `Record` 收到的一模一样」。

导出必须写 `#[no_mangle]`，而工作区 `forbid(unsafe_code)`——所以 `score-deck-wasm` 是唯一不继承工作区 lint 的 crate，且它一行判断都没有：规则要在那儿出现，就该搬回 lib。

### 2. 输入只有两样

一份图（节点、边、端口）与一段日志（每趟一行）。原生从文件读，浏览器从 WS 收；日志的读器就是 `journal`，与 `score --journal` 同一个。**deck 不认执行者**：谁跑的图不重要，重要的是它产出这两样。所以 gravity 那一步要能在这里看，前提是它也是 score 图，或者产出同样形状的日志。

### 3. 布局是纯函数

`(Graph, &[Entry]) -> 一串 token 的矩形`。形状是铁路图：一条从左到右的干线，横轴就是日志的顺序；一个 token 一次发火，同一节点连着发火并成一个 token 并标 `xN`；选择处把**没走**的路挂在 token 下方（标 `skipped`），走了的那条就是干线上的下一个 token；环画成从 token 下方折回自身的回轨。不碰 I/O，所以 native 的 `cargo test` 直接断言位置，不开浏览器；浏览器那一层只做「把矩形画出来、把按键翻成命令」。

这一节改过两次。第一版按「谁喂谁」分层、横轴是发火序号，画出来是一张图而不是一支程序：读的人得自己把图展开成执行顺序。第二版自己画铁路图，形状对，尺寸与圆角出入大——手算的间距不是它的间距（用户裁定 2026-12-04：直接用它的代码，在它的代码上改）。

所以几何是它的：`railroad` 0.3.12 的源码整份拷进 `crates/score-deck/src/rr/`（MIT，`LICENSE` 随附），`mod.rs` + `nodes/*` + 它的 SVG 生成器 + 八个样式表。唯一改动是给 `Element` 加四个读取器（`tag`/`attrs`/`content`/`kids`），因为它只往外吐 SVG 字符串、字段私有。它自己的 doctest 关掉（`[lib] doctest = false`：例子按它自己的 crate 名写），`resvg` 光栅器不编（我们不要 PNG）。

`src/layouts/` 是接缝：把日志搭成它的树（`Sequence` 串 token、某条路没走用它的 `Choice`、环用它的 `Repeat` 的 one-or-more 回轨），拿到 `Element` 树，再走进我们自己的四原语，顺手按状态上色。几何一个数都不经我们的手：同一个例子，它的 `Diagram` 与我们的管线出同一个 `viewBox`（`0 0 360 65`）。配色照它的 `Stylesheet::Light`：纸底 `#f4f1ec`、15px 网格、墨色 `#1a1814`、pill 淡黄绿 `#f0f3c8`、干线 3px 黑。

### 3.1 布局是一个 trait，所以可以换

几何、形状、高亮全在一个 trait 里：`DeckLayout { name, size, places, paint }`。`places` 是「哪个节点落在哪个矩形」，给点击与测试；`paint(&mut dyn Painter, deck)` 自己决定「走过 / 没走 / 选中 / playhead」在这套几何里长什么样。事实（`Tracks`：哪些步、哪些臂没走、转了几圈）在 trait 之外，因为它们与画法无关。

两个实现，`l` 键轮换：

- `railroad`：干线从左到右，选择处的旁路挂在下面，环是一条折回的回轨（几何借 vendored 的 `railroad`）。
- `force`：同一份日志铺成一个场——步与步互相排斥、相邻的相吸、没走的臂系在选择它的步上。回答的不是「什么顺序」而是「哪里密、哪里远、什么挂在外面」。确定性：固定轮数与黄金角起点，没有时钟也没有随机数，所以同一个程序两次画出来一模一样。

新增一个布局不需要动别的：命令、检查器、日志、表视图都不知道布局存在。

### 4. 两个游标，不是一个焦点

空间游标（选中的节点/边）与时间游标（playhead 停在某个 `seq`）是两件事，快捷键各管一件。压成一个焦点，「选中了节点」与「看到了第几次发火」就分不开。

### 5. 全键盘

`/` 出搜索框，输入名字过滤节点与边，图缩放到刚好装下匹配项，不匹配的暗淡；`Tab` / `Alt+j` `Alt+k` 切换，回车落定。选中后改名、改属性、改参数、改边两端；`n` / `e` 新建节点/边，建边时同样用过滤选目标（端口优先，不是节点优先）。

`n` 打的是语言自身的一行：`t = add(b: 3)`，字面量走 CLI `--in` 那同一个读器，读不成字面量的当节点引用，存在与否由检查器说。`e` 从选中节点的出口出发，过滤列表给的是端口（`a.v`、`p.value`）——一个节点可以被同一个列表里它自己的另一个入口挡住，这正是不按节点过滤的理由。

### 6. 编辑都落地，检查器的话是注记

每次编辑都要过 `validate` 与指纹两道门，但**不问它答不答应**：图在搭到一半时必然不合法（刚建的节点还没有源），把「检查通过」当作落地的条件，就等于建不出第二个节点。

所以编辑一律落地，检查器的原话进 `draft`，在画面上是一行注记（`draft: line 8: input `t.a` has no source`），不是拒绝。措辞与 CLI 一模一样，因为它就是同一个函数说的。图被 deck 自己挡下的情况只剩三种，都是 deck 的规矩而不是程序的规矩：一行不是 `name = op(...)`、名字已经被占、没有选中任何东西。

undo 靠值：图是值、有指纹，撤销就是留住上一个值；撤销之后 `draft` 重新算一遍，「退回到合法的那一步」不必额外记账。编辑能落回文本：`source` 给差分，review 与 git 不必换工具。

这一节改过一次（2026-12-05）：原写「要么过 `validate`，要么当场拒绝」，落地 `n` 时撞上「新节点必然没有源」。判据是用户给的：以后还会加编辑功能，中间的不合法状态不可避免——那不是错误，是编辑这件事的形状。

### 7. 两种暗

搜索过滤的暗 = 不匹配；运行态的暗 = 还没值（`waiting`）或永远不会有（`skipped`）。后两个字段 `Run` 里已有，不另算。

### 7.5 页面也能看一场正在写的运行

窗口拿的是通道（`--follow` 起一个线程，发火经 `std::sync::mpsc` 进来）；页面没有线程，也不需要——它按 `journal` 的规矩**重读那个文件**（`?follow=1&poll=250`），只把多出来的那几条交进去。

两条路落在同一个规则上：`Deck::extend`（新的发火进末尾，播放头只在它本来就停在末尾时跟着走）——窗口的线程与页面的计时器都调它，差别只在谁去读文件。读文件那一半是 `journal::Tail`：它记住自己读到哪、名字表到哪，一次轮询只解析新到的字节；文件被压实改写过就比之前短，那是 `Deck::replaced`，日志换掉、镜头与选择不动。所以「谁在喂」不影响「读者看到什么」：被拨回去过的播放头在两条路上都不动。

### 7.6 窗口是画框，镜头是相机，1:1 是上限

页面不再把画布设成布局的尺寸：窗口本身是画框，`deck_fit(w, h)` 把图画进去，画布就是窗口。

两件事分开记，因为它们不在一处：

- **相机**（`view::View {scale, origin}`）管「看哪一块、看多大」。`draw` 在出口处包一层 painter（`view::Scaled`），四种宿主收到的已经都是屏幕坐标——所以图画在哪和点击落到哪不可能对不上，`host_canvas` 的字节协议也没变。命中测试用同一个相机的逆变换（`layouts::hit_in`）。
- **重排**管「这张纸有多大」。`railroad` 在视口宽处按 token 边界折行、竖着摞（`Stack`）；`force` 拿窗口当房间，场按原尺寸居中，窗口比场小则不动它。一个页面不可能比它最宽的那个 token 更窄——terminal 是一个节点，折行不切它。

上限是 **1:1**：窗口像素与页面单位没有共同单位，放大只会让字变大，所以不提供。小图居中 1:1，大图先看清轮廓再往里钻（滚轮，以指针为锚，`clamp` 在 `View` 里，宿主提不出更高的倍数）。

搜索框提交时镜头移到命中的那一块（`fit_to_nodes`：命中项的 `places` 取并集，24 个单位的余量）。在 1:1 下这一步只是**平移**，看起来不像放大；只有被缩过的页面会**回到 1:1**，那才是「绽放」。同一条规则，两种观感。

### 8. 两块屏：轨道与表

同一份日志两种视图。轨道图看得见形状（谁先发火、哪个值跨了哪几道泳道），看不出值；表视图回答「某个 `seq` 上这个列表到底是什么」——行是元素或节点、列是端口或 `seq`，与轨道图切换。数据不用新的：`Entry{seq, node, port, value}` 够拼一张表。两个宿主都有这个开关（`t`），因为它是关于日志的事实，不是关于窗口的：页面把它当成「画哪张图」的第三个取值（`host_canvas::picture(deck, "table")`）。

这一条借自几何节点的电子表格编辑器（[../ideas/106-what-geometry-nodes-teach.md](../ideas/106-what-geometry-nodes-teach.md) §借二，用户裁定同意）：容器体内的发火不进日志这条边界会被表视图显形，那是它该显形的地方。

## 后果

- **一个 crate 不继承工作区的 lint**：`score-deck-wasm` 要写 `#[no_mangle]`，而工作区 `forbid(unsafe_code)`。代价认下：那个 crate 只许有导出，一行判断都不许有——它一旦想「顺手处理一下」，那就是规则长错了地方。
- **工作区第一次有依赖树**：`egui`/`eframe` 与 `wasm-bindgen`/`web-sys` 都进 `score-deck`，两套 optional、按目标与 feature 选。`score-core` / `score-cli` 的 `cargo test` 仍然不联网；变的是 `--workspace` 那一层。零依赖是语言与执行器的性质，不是查看器的性质。
- **多一份要跟的上游代码**：`rr` 是 vendored 的（MIT），上游改了不会自动来。代价认下：我们要改它的画法（加一个 `round_rect` 穿过 painter、按状态上色），而它的节点代码与配色都在手上时，这比绕一层字符串改 SVG 便宜。
- **像素快照不可靠**：canvas 用系统字体、egui 自带字体，两边画出来不一样。断言只落在布局矩形与命令序列上，截图只当人看的参考。
- **实时跟随已在**：`deck <graph.scg> --follow` 把这次运行放到自己的线程上（`run_from_methods_live` 交出每条 entry，通道传给窗口），窗口每帧把到的那几条追加进日志。布局是从日志现算的（`Deck::layout(name)`），所以追加不需要重建任何东西；播放头只在它本来就停在末尾时跟着走，读者把游标往回拨过就不动它。跑挂了的那次把拒绝句原样放进 `message`。头像是「一张图 + 一段日志」这条边界没动：跟随只是谁在跑图。

## 不做

- 不做独立的桌面应用：没有自己的窗口、菜单与文件，输入只有那两样。
- 不套 egui-wasm 进浏览器：它要接管事件循环与画布所有权，而 prism 里这一格只是众多 DOM 元素之一。
- 不自带字体光栅化：文字交给宿主。
- 不把布局写进 JS：布局是 Rust 纯函数，两个宿主共用。

## 验收

- 布局：`crates/score-deck/tests/deck.rs` 的 `the_spine_is_the_log_and_every_step_is_a_token_on_it`（`fork`：五步在一条干线上、次序即日志）、`a_ring_is_one_step_that_turned_five_times`（`acc` 一个 token、`turns == 5`）、`a_branch_hangs_its_skipped_arm_below_the_step_that_chose`（`branch`：`print_2` 挂在 `n` 下面、`print_1` 在干线上）与 `no_two_tokens_overlap`（四份示例：任意两个 token 不重叠）。
- 命令：`search_cycles_then_commit_selects`、`search_matches_edges_by_their_two_ends`（`/` → 输入 → `Tab` → 回车）、`a_rename_is_checked_and_undo_brings_the_old_value_back`、`an_edit_that_leaves_the_graph_unchecked_still_lands`（改名撞名、改边撞 `[*]` 都落地，`draft` 里是检查器原话，undo 回到合法的那一步）、`an_edge_can_be_re_pointed_and_the_old_value_is_kept_for_undo`、`a_node_is_built_from_the_line_you_type_and_wired_from_a_port_list`（`n` 打一行 → 节点在、`draft` 说 `t.a` 没有源 → `e` 过滤出端口 → 回车接上 → 图重新合法）、`a_line_that_is_not_a_node_keeps_its_own_sentence`（没有 `=`、名字被占，都是 deck 自己说的，图不动）。
- 跟随：`following_a_run_hands_over_the_firings_it_will_have`（通道上收到的发火与跑完那次的 `entries` 逐条相同、顺序相同，然后说结束）、`a_followed_run_that_fails_says_why`（bound.score 的 `no method \`recall\`` 原样交到窗口这一侧）、`a_followed_firing_lands_at_the_end_and_leaves_a_scrubbed_reader_alone`（追加到末尾；播放头只在原本停在末尾时跟随，被拨回去就不动；`Done(Err)` 落进 `message`）。窗口本身没有显示环境测不了，验的是这两层之间的那一段。
- 换布局：`a_layout_is_swappable_by_name`（两个布局画的是同一批节点、位置不同，`next()` 轮换回到起点）与 `the_field_is_the_same_every_time`（力布局无时钟无量随机数，两次一样）。
- 画：`drawing_has_one_token_per_step_and_a_rail_that_returns`（圆角是弧、环有回轨、`x5` 在图上）、`the_svg_host_draws_the_same_picture_without_a_window`（同一份 `draw` 走进 SVG；无显示环境也能看）与 `the_canvas_gets_the_same_shapes_the_recorder_sees`（页面收到的图元与 `Record` 收到的逐条相同，尺寸是布局要的那个）。
- 边界：GUI 依赖是 optional——`cargo tree -p score-core -e normal | rg eframe` 与 `-p score-cli` 都是空；`cargo test -p score-core -p score-cli` 不编译 eframe；`--workspace` 那层才带 `--features egui`。浏览器那一半是独立 crate，`cargo tree -p score-core` 与 `-p score-cli` 里没有它，`cargo test --workspace` 不编 wasm。
- 页面看得到的三件（都在 `tests/deck.rs` 里，和浏览器探针一起）：`the_page_can_show_the_table_too`（`picture(deck, "table")` 与 `draw_table` 逐条相同、尺寸是 `table_size`、没有弧）、`a_reader_who_scrubbed_back_is_not_dragged_to_the_end`（`extend`：拨回去的播放头不动，停在末尾的跟着走）、`a_journal_that_was_rewritten_under_the_reader_is_the_log_now`（`replaced`：同一份日志不算新，被压实换过的则整份换掉，镜头与选择留下）。
- 浏览器宿主看得到：`cargo build -p score-deck-wasm --target wasm32-unknown-unknown --release`，把 `score_deck_wasm.wasm`、`web/deck.html`、`web/deck.js` 与一份 `score compile` 出来的 `.scg`、一份 `score run --journal` 出来的日志放在一处，起静态服务，用 headless chromium 打开（探针在 scratch，不在仓里）：页面自称 `deck ok: N`、画布上非纸色像素上万、真 `keydown` 打开 `n`、回车后画面上出现 `draft: …`、外部再写几条发火后画面自己长（`?follow`）、`t` 出表（尺寸换成表的）、再按 `t` 回到原布局、`l` 换力场（画面指纹变了）、页面没有异常。

这一条里写的四件——窗口、SVG、canvas、`n`/`e`——都在代码里，各自的验收在上面。实时跟随见「后果」。

## 相关记录

- [../ideas/104-deck-tracks-and-the-keyboard.md](../ideas/104-deck-tracks-and-the-keyboard.md)：形态、三条判据（全键盘达成率、编辑操作密度、无名字时的定位成本）与代价。
- [0003](0003-the-executable-unit-is-a-graph.md)：deck 看的那张图是什么。
- [../PLAN.md](../PLAN.md) §计划：trace 回调是实时跟随的前置。
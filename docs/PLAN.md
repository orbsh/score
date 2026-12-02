# PLAN：这张图现在是什么，还差什么

设计与裁决在 [ideas/](ideas/README.md)；这个文件记实施终态——已经是什么、还没有什么。写法上的规矩：记当前事实，过时的删掉而不是在后面补一句修正；两遍检查能拦下的错误，不该留到运行期。

## 原则

- 先让一条端到端路径成立，再扩语言。语法与模型以 `ideas/96` 为准。
- 每个阶段有验收命令；红了不往下走。
- 不接 schematic。它的模型是 steps + 控制边，没有端口；score 的端口图与它不是同构。第一个切片自带 runtime，等模型稳定后再决定谁承担执行（`ideas/87`）。
- 类型面按 `Ty` 走（见「类型」），不按「够用的子集」临时裁剪。

## 阶段（都已落地）

- **Phase 0 骨架**：workspace 分为 `crates/score-core`（值、前端、模型、validate、执行）与 `crates/score-cli`（二进制 `score`）；edition 2024，`unsafe_code = "forbid"`，clippy `all`。
- **Phase 1 文本 → 图**：lexer 认标识符、整数、字符串、`->`、`-->`、`-[`、`]->`、`<`、`|`、`>`、`(`、`)`、`{`、`}`、`,`、`:`、`=`、`@`、算术与逻辑符号、`#` 注释；parser 按行分组，行首 `->` 接续、`-->` 从头分叉、`-[expr]->` 条件分叉；调用 = 名字 + `<in|out>` + `(args)`；模型是 `Node { name, op, args, out_port, line }` 与 `Edge { from, to, guard, line }`。
- **解析期报文的措辞**：拒绝时说读者写的那一行原文，不印内部表示——`lexer::spelled` 把 token 还原成 `->`、`0`、`x`、the text `abc`，行尾说成 `the end of the line`（原来 28 处 `{other:?}` 会印出 `Some(Int(0))`、`Some(Tok::RBrace)`）。测试 `a_parse_refusal_says_what_the_reader_wrote` 钉住六条措辞，并断言拒绝里不出现 `Some(`、`None`、`Tok::`。
- **`-->` 只起一行**（已裁决）：行首的 `-->` 从本组的头另起一支——`v -> enrich<v|>` 之后接 `--> aa<v|>` 得 `v.out -> enrich.v` 与 `v.out -> aa.v`，换成 `-> aa` 则是 `enrich.out -> aa.v`；组头跨续行保留。行中写法（`v -> enrich --> archive`）**不是本语言**：`run_steps` 只认 `->`，现在给它一条专门的报文 `` `-->` begins a line: it goes back to the head of the group, and cannot continue a step — write the fork on its own line ``，`docs/ideas/96-syntax-v0.md` 的链一节同步改成行首例子。`examples/fork.score` 与测试 `a_line_that_begins_with_the_long_arrow_forks_from_the_head` 钉住两种写法的边。
- **入口的名字被一步占用时说清是谁**：`input a: Int` 后面写 `a = lit(value: 5)`，原来报 `` `a` is bound twice ``——把入口当成一次普通绑定。现在是 `` `a` is this program's input; a step cannot take that name ``，绑定两次仍报「bound twice」，`a_name_declared_twice_is_refused_not_overwritten` 里多了这一条。
- **「不 panic」这条承诺也管到运行时**：`nonsense.rs` 的 `check` 原来只跑 parse 与 validate，现在凡是通过两道门、**且没有环**的变异体也跑一遍 `exec::run`（环的圈数由它自己的守卫决定，变异成恒真会跑不停，故跳过；其余由容器大小与 1000 帧上限兜住），整份文件仍 2 秒跑完。变异检查：把 `lit` 植入 `panic!` 后测试立刻红（`panicked on a hand-written case`），撤回后绿。另做过一次 1500 个随机变异程序走 CLI 的采样，退出码全在 0/1/2，无 `panicked`。
- **算子表与 README 的那份清单对得上**：`ops::names()` 是表的全部名字，`the_operator_list_in_the_readme_is_the_table` 断「README 的清单 == 表去掉 `input`/`param`」（这两个是节点种类，不是算子的活），并断言词数 `fifty-seven` 与条数一致、中文孪生是同一份清单。加一个算子忘了改 README 会红。
- **一百万次发火是最后一道网**：守卫恒真的环靠 `fires > 1_000_000` 收住，报文 `` the run passed 1,000,000 firings and nothing settled ``。这条路径以前没有测试——一百万次发火在 debug 下要 11 秒，所以测试是 `#[ignore]`（`a_run_that_never_settles_stops_at_a_million_firings`），`cargo test -- --ignored` 才跑；release 下这个测试 2.6 秒。
- **`validate` 的两个数只数程序自己的图，文档没说**：`recursion.score` 顶上 3 个节点、两个体里还有 13 个（`fact` 10、`same` 3）、仅有的两条边都在体里，而 `validate` 说 `ok (3 nodes, 0 edges)`——一个绝大部分是 def 的程序看起来像在说谎。README 在 `graph` 那段补一句（体是另一张图，不折进这两个数里），`the_count_is_the_program_s_own_graph_not_its_bodies` 同时钉住这两个数与 `graph` 列出 `body of fact` 及体内两条 `[*]` 边，说明节点和边去哪了。
- **体是一个作用域，但三条拒绝都叫读者去挪行**：README 的约束写着「子图的内部从不连到外部，只经过它的类型化端口」——这条线确实在 parser 里执行，可是怎么执行的：体里读一个**外面的步骤**（`a = lit(...)` 在 def 之前，体里 `add(a: a, …)`）回来 `` `a` is a step on line 1, and a step's value is read after it fires: the line that reads it goes below it ``——行号是对的，建议是假的，那行往下挪永远挪不到体里；体里读**入口**更糟，一路过 parse 到 validate 才被拒成 `` unknown node `n` ``（它不未知，它不可见）；一个体读**另一个体**的名字同样报成排序问题。现在 `Decls.steps` 记 `(行号, 作用域)`，`read_declarations` 靠花括号深度认体（`opening`/`body_of`），作用域一路穿到 `parse_lines`→`apply_arrow`→`run_steps`→`parse_step`→`arg_value`，四种情形各有各的句子：`` `a` is a step outside `f`'s body (line 1): a body reads its parameters, not the program around it ``、`` `n` is this program's input (line 1): a body reads its parameters, not the entry ``、`` `inner` is a step in `a`'s body (line 2), and a body's names are its own: nothing outside `a` reads one ``，而**同一个体里写在下面**的名字仍然拿到排序句（`a_name_from_another_scope_says_which_scope` 五条，含这一条反例）。
- **无名字的步骤怎么编号，文档说的是代码没做的**：README 写「按算子名加序号起名，从 1 开始——`print_1`、`print_2`」，读起来是每个算子各数各的；代码里 `auto` 是**一个计数管全文件**：`a -> dbl -> print` 得到 `dbl_1` 与 `print_2`，而那是全程序唯一的 print。这些名字正是 trace、日志和报错要带的东西，读错就要去 grep 一个不存在的名字。文档改成终态（一个计数、给 `dbl_1`/`print_2` 的反例），`unnamed_steps_are_numbered_once_across_the_file` 钉住两半：跨算子共用计数；链上汇入已有节点的那一步（`b -> big<b|> -> print`）不占号，所以后面仍是 `print_1`、`print_2`，五次发火。
- **文档说了、没人守的那两句（指纹的范围）**：README 讲指纹覆盖什么，两条最要紧的断言此前一个字都没有守——「属性永不改变一次运行，所以不进指纹」（改一行 `@doc` 就作废手上所有日志，是把注释变成破坏性编辑）和「节点在文件里往下挪不是变化，日志照样续跑」（同理，空行也是）。现在 `an_attribute_renders_but_stays_out_of_the_graph`（同一个图带 `@doc`/`@tag` 与不带，指纹相同、渲染还在原位——def 签名后、声明行后、节点行末——且两次 run 的 `values` 逐条相同；顺带给 `@tag` 第一个断言，之前它在测试里一次都没出现）与 `a_node_s_move_down_the_file_is_not_a_change`（空行与注释不改指纹；改字面量、换节点顺序要改；再把「加注释前写的日志续跑等于什么都没做」跑一遍）钉住。顺带核了 README 里 36 处反引号引用的报文，逐条在测试里都找得到，报文层没有缺口——缺的是这种没人引用的行为承诺。
- **日志截在行中间，报的是 JSON 的事**：手截的残片（截在最后一行中间）回来 `line 5: unterminated string`——那是读器内部的话，读者的问题是「文件断在哪、还剩哪些发火」。现在 `journal::read` 认「源不以换行结尾且最后一行读不动」这个形状，报 `` line 5: this journal stops in the middle of its last line — a line is one firing, and the rest of that one was never written ``；截在行与行之间仍是「少一次发火的日志」，照读（`a_journal_cut_mid_line_says_where_it_stopped` 两头都钉住）。顺带补了 `--resume j --journal j` 同一路径的测试（`a_resume_may_write_the_journal_it_read`）：先读后覆写，跑完的日志写回自己一个字节都不变——换个写入顺序就会把要续的那份日志静默盖掉，而原先所有测试都用两个路径，谁也看不见。
- **命令打错被当成程序的问题回答**：`score grahp file.score` 先读文件、再 parse、validate，最后才报 `unknown command`——所以文件错时回来的是一句 `parse error`（读者从没要求跑这个程序），文件不存在时更糟：只报 `cannot read`，那个拼错的命令一个字都没人提。命令行现在在打开文件之前判完（`unknown command` 退出 2，不读文件），`--help=x` 也从「unknown flag `--help`」（把一个认识的开关叫成不认识的）改成 `` `--help` takes no value ``，与 `--trace=x` 同一句。`a_mistake_about_the_command_line_is_answered_before_the_file` 三例：拼错的命令 + 不存在的文件、拼错的命令 + 坏文件、`--help=x`，都断言退出 2 且没有读/解析文件的痕迹。
- **运行期报文里两条不说到哪找**：README 承诺「运行期失败说清节点与行」，但守卫里的算术在 `deliver` 里求值，失败只报 `` division by zero ``（既没节点也没行，读者会去找一个根本没写的 `div`）；调用体没产出出口时只报 `` `y`: the body produced no `out` ``（有节点没行）。现在两处都过 `placed()`：`` `n` (line 3): division by zero ``、`` `y` (line 4): the body produced no `out` ``。顺带核了 exec 里其余从没人读过的运行期报文，能走到的六条进 `a_runtime_refusal_says_which_node_and_which_line`（守卫除零、调用没出口、`map` 的 `xs` 不是列表、`filter` 的体不吐 Bool、`div`/`mod` 除零），每条都断言带行号。
- **检查器的报文没有表，入口的类型没人查**：parser 的拒绝句有一张表，validate 里的 46 条字面量却有一批从没被断言过——`add` 没有那个出口端口、一个端口既给实参又接边、`match.on` 给了字面量或给了不存在的节点、臂名不是该和的变体、臂的形参不是变体的字段、`get` 读一个 struct 没有的字段、`unknown node`。`a_checker_refusal_is_pinned_where_a_program_can_reach_it` 按程序真能写出的形状逐条钉住（九条，都断言带行号）。顺带查出真缺口：`input p: Nope` 让 validate 回 `ok (2 nodes, 0 edges)`，到 run 才被拒（`` `p` is `Nope`, which this program does not declare ``）——「过两道门就等于能跑」因此不成立。入口的类型现在和 def 形参、struct 字段一样在 validate 里查（`check_named`），报文 `` `p` names the type `Nope`, which this program does not declare `` 带入口那一行。剩下几条（`edge from/to unknown node`、validate 里的 `needs on:` / `only takes on`、`when` 的「takes a value, not a def」）由 parser 先拦或程序根本走不到，属内部不变量，不追。
- **名字只有一个命名空间，占用了就说被谁占着**：算子、步骤、def、类型、变体、形参、`const` 与入口共用一套名字，`held()` 一处回答「这个名字已被什么占着」（`Held` 说成人话：an operator / a step / a variant of `E` / this program's input …），每个声明点——`const`、`input`、`def`、`enum` 名、变体、`struct`、步骤绑定、形参——都问同一句，报文是 `` `add` is already an operator; a def cannot take that name ``。此前只有「同一种声明写两遍」和 def↔步骤/类型这三条被拦，跨表的全静默通过、由查表顺序决定谁赢：`def add` 让文件里每个 `add(…)` 都调到它，`struct add` 让算子再也调不到，变体能顶 struct 的名字（`Circle(r: 1)` 造出的是变体而不是结构），`enum` 能顶步骤的名字，形参能顶算子的名字。`a_name_declared_twice_is_refused_not_overwritten` 的表里加了 14 条，每一对一行。
- **「答案能被 `--in` 读回去」只是句子，没人跑过那一对程序**：README 把 `to_json` 称作出口并断言「一个程序的答案能被 `--in` 或续跑读回来，变体写成 `{"variant":"Circle","fields":{"r":2}}`」。值层面有测试，跨进程这一层没有——`an_answer_written_as_json_is_read_back_by_the_command_line` 现在写两个程序：一个造 `Circle` 印 `to_json`，另一个拿 `input s: Shape` 读回去再印一次，两次输出逐字相同（一个编码两个方向），并钉住缺字段时 `--in` 的报文（`` `s.r` is missing: `Shape.Circle` declares it as Int ``）。
- **`--in` 的十种写法只靠人手试过**：一条命令能给的值的形状（负数、末尾空格、空值、半截列表、`5x` 这种「值后面还有字」、`null` 落到 Unit）此前没有测试；`trailing text after the value` 这句只在 `journal.rs` 里活着，没人读过它。`a_value_on_the_command_line_is_read_the_way_a_value_is_written` 把六种形状钉住，顺带钉住分界：读不出值算命令行错（退出码 2）、读出来了但类型不对算程序的错（退出码 1）。
- **日志文件的形状没人看过**：README 把日志写成「每次发火一行 `seq`、`node`、`op`、`port`、`value`，前面一行头带版本、图指纹、入口值」，但没有任何测试打开过那个文件——写和读是同一个人，字段改名或顺序变化两边一起变，测试全绿。`the_journal_is_the_lines_the_readme_describes` 现在逐字节比对 `sum.score` 的五行（含 `"value":null` 这个 `print` 的落点）与 `entry.score --in budget=5` 的头（`"in":{"budget":5}`，也是续跑比对入口值的那份数据），顺带钉住 `journal: N entries -> <path>` 这一行。
- **两个「跑到尽头」的上限：帧上限有测试了，发火上限只进了文档**：`a_recursion_with_no_arm_that_stops_is_stopped_by_its_frames` 钉住 `` `down` went more than 1000 frames deep; the recursion is not terminating ``（0.02 秒）；README 早就写了帧有上限（1000）。另一个 `the run passed 1,000,000 firings and nothing settled` 之前**文档里没有、测试里也没有**——一个一直发火停不下来的环要 12 秒（debug）才撞到，太慢，所以只把这句话写进 README 中英（「一直发火、始终停不下来，会在第一百万次发火处停下」），测试不跑。trace 的缩进也第一次被钉：`a_call_body_follows_its_call_one_frame_deeper` 用 `recursion.score` 断言调用没有自己的行、每深一层两格、最深 12 格（6 层：5,4,3,2,1,0），而 `ok (3 steps)` 只数根帧。
- **容器体的额外形参此前一条断言都没有**：README 说「元素之后（`fold` 是累加器之后）的参数在调用处按名字给，体里当普通参数读」，`examples/capture.score` 也在用（`filter(f: over, xs: xs, limit: limit)`），但 `cap:`/`limit:` 在测试里一次都没出现，三条相关报文（缺参数、名字既不是容器的也不是体的）也没人钉。`a_body_may_take_more_than_the_element` 现在把 filter/map 的额外参数跑出值、`fold` 的第三个参数（累加器之后）跑出 406、并把两条报文逐字钉住。
- **`--help` 从「查几个词」改成逐字**：原来只断言输出里含 `validate`/`--in`/`exit 0` 等九个词——删掉一整行（比如刚加的那句「这四个属于 `run`」）不会有任何东西变红。现在整段逐字比对（`the_help_is_the_help`），并断言裸命令得到的 usage 恰是 help 的第一行，两份描述不会走散。
- **解析期的十句老话也没人钉过**：`a_line_that_does_not_parse_says_what_is_missing` 收八条（def 体里声明 `input`、第二个入口、列表/记录在行尾没闭、`List<…>` 少了 `>`、调用后还有尾巴、箭头后面没步骤、`const` 不是字面量），表格里逐字；`what_a_value_or_a_shape_is_wrong_about_says_which` 又补两条运行期的（`sort_by` 键混装、`sort_by` 键是列表）。这些原都是「写了但没人验」的报文，改坏了不会有任何东西变红。
- **说不清话的报文：`rand.sides` 印类型不印值**：`rand(sides: 0)` 报 `` `rand.sides` wants a positive Int, got Int ``——「got Int」等于没说，`0` 才是要看的东西（同一个算子族里 `as_int` 用的是 `{other:?}`）。改成 `got Int(0)`。顺带扫了「哪些报文没有任何测试钉住」：有六条用户真能碰到的（`get` 缺字段、`get` 拿到非记录、`sort` 混装、`rand.sides` 零、`range` 步长零、`del` 缺字段）加一条 validate 的（条件边与无条件边混用）此前全无断言，一并进 `what_a_value_or_a_shape_is_wrong_about_says_which`。另有一批是防御性的（容器只该由运行时驱动、`param` 永不发火、帧内部不变量），程式里走不到，不追。
- **`skipped` 与 `waiting` 不互斥，文档却说成像互斥**：`skipped` 数的是「没发火的节点」（`!fired && !seeded`），所以压着到达却一次没发火的节点**两边都算**——3 个到达、`collect(n: 5)` 的程序报 `ok (3 steps, 2 skipped)`，同时 `waiting:` 点名 `batch`；README 原文把两者写成对照（「根本没轮到的才算 skipped，只有压着到达的才叫 waiting」），读者会去找两个根本不存在的节点。行为是对的（`p` 既没值也没发火，必须出现在跳过里），改的是措辞：`skipped` 数是没发火的、入口不算（它是被给值的），waiting 是其中还压着东西的那部分，两者不互斥。`a_node_that_never_fires_is_skipped_even_when_it_waits` 钉住 skipped 的两个名字与 waiting 的条数。
- **同一程序跑两次是同一运行**：README 此前**没有**说过「同样的程序加同样的入口值是确定的」——用户裁决「全局是确定的，不确定是因为决定的那部分不能观测」，而文档和测试都没接住这句。`a_run_is_the_same_run_twice` 把 42 个 example 各带 `--trace` 跑两遍、逐字节比对（发火顺序也在内），并断言唯一用到 `rand` 的示例是 `roll.score`，第二个摇骰子的示例出现就红。README 中英各补一句，并把 `rand` 说成唯一的第二个答案来源（它把数记进日志，所以续跑不重摇）。
- **「跑完的日志续跑是 0 步」也扩到整个语料**：`every_example_runs` 现在对 43 个 example 各跑两遍——先记日志，再原地续跑，要求续跑的第一条 `ok` 是 `ok (0 steps,` 且**没有任何 `print: ` 行**（副作用没被重做）。只有一条不严格相等：`branch.score` 续跑报 `ok (0 steps, 1 skipped)`——回放会把被守卫拒下的那个到达再走一遍，于是 skipped 重算一次，但不发火；测试按前缀断言并在注释里写明这个差别。PLAN 原来就写着这条承诺，没有测试走过。
- **日志的两个承诺一直没被验过**：README 说「这个工具不认识的版本直接拒绝…而上一个版本——头上没有入口值的那种——仍然能读」，测试却只钉了两个**拒绝**（v4、v1），`*v == OLDEST` 这条接受路径从没被走过；现在 `a_journal_from_another_version_is_not_replayed` 里把真日志改成 v2（去掉 `,"in":{}`）并读回，断言指纹相同、入口为空、条目数不变。第二个承诺是头上那个入口值真被用于续跑：入口节点从不进条目（值只在头上），`a_resume_takes_the_entry_from_the_journal` 只留头行续跑，输出与首跑逐字相同。
- **带值的开关只带一个值**：`--journal a --journal b` 一直让后一个静默赢，而 `--in n=1 --in n=2` 早就报「同一个名字给了两次」——同一条理由（第二个值赢了，这次运行谁都没要求）两种待遇，第一个路径被写的人还以为日志在那儿。`--journal`/`--resume` 现在都报 `--journal is given twice` / `--resume is given twice`（退出码 2，运行不发生、两个路径都不写），`a_path_given_twice_is_a_mistake` 钉住；`--trace` 重复不拒（两次要求同一件事，无害）。`graph --trace` 这类「认识的标志在这个子命令上没意义」当时仍被静默接受，已按同一条原则改掉：`--in`/`--trace`/`--journal`/`--resume` 只属于 `run`，其余命令拿到就报 `` `graph` takes no `--trace`: it does not run the program ``（退出码 2，什么都不印），`a_command_that_does_not_run_takes_no_run_flags` 四个命令各钉一条，`--help` 里也写了这四行属于 `run`。
- **两份元素不同的列表接起来还是列表**：`cat(List<Int>, List<Text>)` 的静态类型曾是表里那条「要么列表要么文本」的联合——`List<Any> | Text`，于是交给任何列表端口都被拒（`` `s.xs` wants List<Any>, got List<Any> | Text ``，读起来像同一个类型在拒绝自己），而手写 `[1, "x"]` 是 `List<Int | Text>` 一路畅通。现在两边的元素类型取并集（`List<Int | Text>`，与手写同一份），文本接列表那条仍取 `List<Int> | Text`（不再退化成 `List<Any>`），拒的时候点名实际那份表。`two_lists_of_different_element_types_make_one_list` 三段钉住：类型等于手写那份、`sum` 在元素上失败并点名、文本接列表仍在读程序时被拒。
- **每个示例都被跑一遍**：43 个 example 里 5 个声明了入口，跑它们得先知道给什么值——此前没人说过，`run examples/purchase.score` 只会得到「gives it no value」。现在入口示例把值写在注释里（``# 跑它：`# in purchase = {…}` ``），`every_example_runs` 走目录、按自带的值跑每个文件、要求退出码 0 且末行是 `ok (` 或 `waiting: `；新加的 example 不带上值就红（少给 `--in` 直接是运行期拒绝）。数量变了要改测试里那个 43，也是提醒。README 中英各一句说清这个约定。
- **负计数在 `take`/`drop` 里也拒**：`take(n: -1)` 原答 `[]`、`drop(n: -1)` 原答整份表（`n.max(0)` 静默夹到 0），而 `range` 早就拒负计数——同一类笔误两种待遇。现在两者都报 `` `take` wants a count that is not negative ``，越界截断的语义不变（`lists_flow_through_operators` 里补了 `take`/`drop` 两条断言）。README 中英补了这句：越界报错、切片截断、负计数拒绝。
- **容器体在 trace 里只有一行**：`map`/`fold`/`match` 的体逐元素跑在模板子运行里（`run_element` 把 `trace` 写死成 `false`，子运行的 `entries` 也丢掉），所以 `containers.score` 五个元素只印 `ys (map) -> [1, 2, 3, 4, 5]` 一行——同一个原因让容器体不进日志、run 停不进容器中间。这是有意的边界（一份 16000 元素的 trace 不是这一行要干的事），`a_container_body_is_one_line_in_the_trace` 把 `containers.score` 的八行整段钉住，README 中英各补一句；要让容器体也进 trace 就得把 `trace` 传进 `run_element` 并给子运行的节点名加前缀，属于改输出面，等裁决。
- **两条红了很久的测试**：`a_second_default_arm_is_refused` 用 `build()`（它要求 validate 通过）去验一个「必须被 validate 拒」的程序，构造上必红，从写下的那次提交起就是红的；`a_resume_keeps_the_arrivals_a_batch_had_not_taken_yet` 找 `print_6` 这个节点名，而自动起名早已改成按无名字段从 1 数（现在是 `print_1`），改成按 `op == "print"` 找。两条一直没被发现，是因为验收时用 `awk` 把 `test result` 行的 passed 数加起来报了总数——`FAILED` 那一列不算进去。现在验收看的是 `grep 'test result: FAILED'` 为空。
- **自动起名不跳号**：没有名字的一步按 `算子_序号` 起名（从 1 开始，`print_1`、`print_2`）。链上汇入已有节点的那一步（`a -> c<v|>`）不造节点，但原来的写法先生成名字再发现是汇入，于是白占一个号——`print_1` 之后接 `print_3`。现在先判「是不是汇入」，是就不占号（`an_unnamed_step_takes_the_next_number`）。README 中英补了两句：没名字的一步怎么起名、调用在 trace 里没有自己的行（体的发火按帧缩进）而 `ok (N steps)` 只数根帧。
- **`print` 的渲染写进文档**：表 `[1, b, {k: 1}]`、记录 `{qty: 2, sku: a}`（字段按名字排序）、变体 `Full {v: 7}`、文本原样不带引号——`a_value_prints_as_text_and_that_is_not_json` 五种形状各一条（另加 `to_json` 的两条对照），并钉住后果：`to_text(3)` 与 `to_text("3")` 相同，`to_json` 才分得开（`3` 与 `"3"`）。README 中英此前只说 `to_text` 渲染得像 `print`，没说 `print` 长什么样。
- **`waiting:` 说清是哪道门关的**：每个端口都到齐、却因为 `when` 为假而没发火的节点，原来报 `` holding an arrival ``——读者会去找一个并不缺的值。现在报 `` its `when` said false ``；`when:` 写常量（`zip(when: false)`）与写名字（`zip(when: no)`，`Arg::Ref` 的取值在源节点的出口上）两条路都覆盖，`a_run_says_what_it_left_waiting` 里各一条。
- **队列上限有名有姓**：一个槽位最多压 1024 个没被用掉的值，第 1025 个到就停下并点名——`` `z.a` already holds 1024 values its node has not used (limit 1024): the producer runs ahead of its consumer ``；`collect(n:)` 把自己的 n 抬成该槽位的上限（1100 个值的批次可以攒，`a_collect_lifts_the_limit_to_its_own_n`）。两个测试都程序化生成 1025/1026/1100 条边：恰好压到 1024 仍算通过，多一个才拒（`a_slot_that_goes_past_its_limit_names_itself`）。README 早就写了这条，代码里也一直是这么做的，只是没人钉过。
- **每个算子都在某个 example 里露过面**：`every_operator_appears_in_an_example` 扫 `examples/` 全文，要求表里每个算子（除 `input`/`param` 两个节点种类）与 `match` 都在某处被调用。加 `examples/sundry.score` 补上原本没人用的八个——`min`、`max`、`abs`、`ge`、`eq`、`ne`、`upper`、`tag`（`tag` 取变体名：`High(n: 3)` → `High`）。加一个算子不配 example 会红。
- **排版不进指纹**：声明写成一行或摊成多行、链写成 `x -> y<v|> -> z<v|>` 或拆成两行，指纹都一样（`layout_does_not_change_the_graph`）。这是日志能在程序被重新排版后仍然有效的原因——行号不进指纹，布局也不进。
- **端口把值交给一支臂**：端口上只要有守卫，几条臂是一起判的——第一条成立的守卫拿走值，`[*]` 只在都不成立时拿（`exec::deliver` 的 `exclusive`），所以带守卫的环用 `[*]` 打印只得收尾一次；没有守卫时值送到每条边（扇出）。同一端口上第二条 `[*]` 现在 validate 期拒（以前静默跳过，`skipped` 里多一个节点），报文说清「第一条拿走守卫没拿的全部，其余永远不发火」。
- **Phase 2 validate**：节点名唯一、算子存在、端口存在且类型匹配、条件里只点源节点的出口、同一源端口的条件分支必须有 `[*]` 兜底且不与无条件边混用、环的回边必须带条件、边上的类型、def 体的图也查。每条错误一个测试，措辞钉死。
- **Phase 3 执行**：单线程工作表；节点入参齐了就发火，出口值按守卫投递；运行结束时报告还压着到达的节点（`Run.waiting`，CLI 打成 `waiting:` 一行：`collect` 缺几个、哪一边没来）。
- **Phase 4 CLI**：`score validate|graph|source|run`；`run` 带 `--trace`、`--in name=value`、`--journal <path>`、`--resume <journal>`；退出码 0 成功、1 解析/校验/执行错误、2 用法错误。
- **验收现状**：179 测试（smoke 150 + cli 26 + nonsense 3）、clippy `-D warnings` 0、43 个 example 全绿，且每个 example 记日志后原地续跑都是 0 步——两条都在测试里：`every_example_runs`（带入口的五份由测试给值，断的是「跑得起来且发过火」）与 `every_example_round_trips_through_source`（导出再读回指纹相同），所以换机器跑 `cargo test` 就够了，不必再手工扫一遍。

## 语言表面

- 一行一个步；`name = op(...)` 造节点。字面量包括写出来的清单与记录：`lit(value: [1, 2, 3])`、`[]` 是空表、`{sku: "a", qty: 3}`、`{}` 是空记录，元素/字段的值只能是字面量（写名字就是引用，引用是边的事），两者可以互相嵌套，`const` 也能装；类型取元素的联合（`[1, 2]` 是 `List<Int>`，`[1, "a"]` 是 `List<Int | Text>`，`[]` 是 `List<Any>`），所以 `def f(xs: List<Int>)` 接 `["a"]` 在读程序时就拒（`` `f.xs` wants List<Int>, got List<Text> ``）。实参只能是名字或字面量，不能是调用——嵌套在这门语言里就是边（图能显示、检查、续跑的东西），所以 `print(value: keys(r: x))` 报「give `keys` a node of its own」，`x = n -> double` 报「`x = ` takes one call」。名字不是步：`b = a` 与 `b = a<|out>` 被拒并给出改法 `b = id(v: a)`（`id` 也是 def 把形参原样交出去的唯一写法）。
- 端口写在调用上：`one -> pick<c|out>(a: 1, b: 2)`；端口 spec 必须在实参之前。从链上进多参数 def 时要写入口端口 `<p|>`。
- 边：`->` 无条件、`-->` 从头分叉、`-[expr]->` 条件、`[*]` 兜底（兄弟条件都不成立才投递）。守卫保留表达式语言（`-[a < 3 && b > 0]->`），在声明门降级成 selector 节点——它不是第二套语义。
- `def` 一入口一出口：多出口被 `parse_def_header` 拒（「declares several exits」），零出口也拒。要多给两样就装成一条 record / 一个 struct 从出口出去。调用是节点，`op` 就是 def 的名字；体只存一份（`Graph.defs`），运行期按帧跑，所以递归可行——签名在体之前注册，体内可以点自己，深过 1000 帧报「这次运行没有收敛」。
- 容器 `map` / `fold` / `filter` / `any` / `all` / `sort_by` / `group_by` 把 body 当 def 用——克隆一律排到整份文件读完之后（`Decls.pending_subs`），按轮解析：体里还有待建克隆的体先等一轮，所以「体里再套容器」与「体被当容器体再克隆」都对；一个要拷贝自己的体在解析期就拒（没有底）。body 的形参除元素（`fold` 还有累加器）之外的由调用点按名字给值，所以外层值靠显式传参而不是捕获。`map` 的输出类型是 `List<T>`，`T` 取 body 声明的输出类型（写进 `node_tys`）；`filter` / `take` / `drop` / `reverse` / `sort` / `sort_by` 保持输入的列表类型；`fold` 给 body 为累加器声明的类型；`at` 给回元素类型；`push` 的结果是「原元素类型 | 推入值的类型」。
- 环靠条件终止：回边是带条件的臂，条件不成立那一轮不投递；初值来自同端口的普通边（没有单独的 seed 节点）。无条件回边被 validate 拒。条件永不失败的环是 service run（[92](ideas/92-streams-and-batches.md)），未做；100 万次发火上限只是解释器的安全网。
- 递归用 `when:` 收住：任何节点都能带 `when: <Bool>`（节点自己的一根入参，不是端口），不成立就整轮不发火。`select` 是选值（两条臂都算完），与 `when` 不是一回事。汇合点是「一个参数的一条入边」：两路接进同一端口，哪条臂发火就用哪个值（[89](ideas/89-edges.md) 的 OR 汇合）。
- 入口是声明：`input name: Type` 造一个没有入边的源节点，一个程序只能有一个；值由 run 给（`--in`），不给拒、类型不合也拒。`--in` 的名字先查：给一个没声明的名字报「it takes `budget`」（什么都不收的程序直说 it declares none），所以名字写错与值没给是两个问题、先答名字那个；`--in` 同名两遍直接拒。它是 `ops` 表里的一行但 `apply` 到它是错误——它不是一步，值只能来自 run。入口是静态与动态的交界：声明成 `struct` 的值按形状查（`admits()`，逐字段递归，**不设深度上限**——走的深度由声明本身决定，有上限就会悄悄停止检查），list 逐元素递归（错点出 `xs[1]` 这样的下标），和类型按变体查（标签必须属于这个和、字段必须是该变体声明的那些，`examples/policy.score` 的 `Order` 带着一个 `Tier` 字段从入口进来）。
- 导出两条出口：`graph` 是清单（分段、给人读、带 def 体，不保证能再解析；值按读者写法印——文本带引号、引用带 `@`、记录印成 `{sku: "a"}`），`source` 是源码（43 个 example 导回来指纹相同，测试钉住；`const` 也作为声明原样保留——`const` 不进指纹是有意的，值改了它就被替换进字面量，图本身变了）。
- 属性只有 `@doc` / `@tag`；消费方是渲染与导出，不进指纹、不影响运行。能落的位置是声明（`def` / `enum` / `struct`）与一行里的第一个节点；字段上没有。
- 声明可以写在一行（`enum S { A { x: Int } B { y: Int } }`、`struct P { n: Text, a: Int }`）或摊成多行，两种写法指纹相同。同名声明一律拒（见「报错」）。

## 检查（两遍，都不可选）

- **parse** 检查「文字与已读到的声明」：形参是否存在、变体带不带这个字段、`match` 各臂类型是否一致、实参类型是否合端口、守卫的类型、重名。
- **validate** 检查「装配好的图」：端口存在、条件分支必有 `[*]`、环的回边带条件、边上流过去的类型、def 体的图（按内容指纹去重，所以同一份体不会查两遍）。
- CLI 每条命令都先跑这两遍，所以「通过」等于「能跑」。没有类型推断：每个类型要么是程序写下的（端口、字段、签名），要么是读的时候记下的（`Graph.node_tys`、`types::known_ty`），两者都只是查表。`parse` 收尾时 `types::record_derived` 把「表里没说、程序却定得下」的类型写进 `node_tys`（字段读、调用出口、字面量、list 取元素、容器的元素类型），所以 `graph` 清单显示的就是检查时用的那些类型；表里已经写明的（`mul` 是 `Int`）不再重复。`node_tys` 不进指纹，导出的源码也没带它——重读一遍自然重新算出来。
- 前端对废话也不 panic：`tests/nonsense.rs` 拿 example 做语料做定种子变异（改字节、删字节、截断、换位，约一万四千个变体），外加手写畸形输入，要求返回而不是 unwind；同一个文件也变异日志与 `--in` 的 JSON（那是另一个手写扫描器）。

## 类型

- `Ty` 是 `Int` / `Text` / `Bool` / `Unit` / `List<T>` / `Record` / `Any` 加 `Named`，再加未命名和。端口上可以写 `enum` / `struct` 声明的名字，未声明的名字被 validate 拒（「names the type `Nope`, which this program does not declare」）。
- **不按类型拆名字**：`Ty::Union` 进类型代数——端口写 `Text | List<Any>`，值本身带 kind，运行期按 kind 分派；成员按 `name()` 排序去重（`Ty::union`），换个写法还是同一个类型。`accepts` 的两条规则：声明接受任一成员即可；一个和值送到只要一种类型的地方，除非那种类型接受它的每一个成员，否则拒（此处不收窄）。唯一的收窄在检查器里：`cat` 两边实际类型相同时输出就是那个类型。所以 `len(x: Text | List<Any>)` 取代 `len` + `count`，`cat` 取代 `concat` + `cat`。具名和（`enum`）仍是用户面唯一可声明的和，`match` 只吃它。
- `struct` 是静态侧：名义的（`Person` 不是任何别的 record），字段带类型，读字段键要写出来并带出该字段的类型，键不在声明里是错误。`record` 是动态侧：形状未知，`Ty::Record` 故意不带字段，`get` 恒为 `Any`。动态算子 `put` / `keys` / `has` 只吃 `Record`，把 struct 值喂进去是类型错误——字典不能悄悄吞掉结构。
- `lit` 的类型来自它的值（`lit(value: 5)` 是 `Int`，`lit(value: [1, 2])` 是 `List<Int>`——清单的类型取元素的联合，空表是 `List<Any>`），所以 `when:` 与端口类型读程序时就查得出来；只有真动态的来源（`get`、容器回吐的 `Any`）落到运行期。字面量可以取负（`-3`）；`i64::MIN` 没有写法。
- 和类型由 `match(on: s, Circle: f, Rect: g)` 消费：臂的形参必须就是变体的字段（同名同序），每个变体都要有臂，臂可以点任何 def —— 写在下面也行，体在整份文件读完之后才克隆；`[*]: g` 是默认臂，不带参数（各变体字段不同，它看不到载荷），所以加一个变体不会打破已有的 match。臂的产出必须同一类型，记在 `node_tys`，`graph` 显示成 `.out: Text`。被 match 的值不必来自构造器：参数声明成和类型就够。
- 动态侧还缺：没有单独的 null 类型（外部 JSON 的 `null` 读进来就是 `unit`，`input u: Unit` 接得住，所以「字段在」和「字段是 null」分得开，但 null 本身不是一个可判断的值）；也没有能装下所有动态数据的统一类型（`serde_json::Value` 那种）——删键是 `del(r, key)`（缺键报错，与 `get` 同一口径，两者都返回新值）。键序是 BTreeMap 的字典序。
- JSON 只在边界进出：`to_json` 用日志那套编码把值写成文本（变体出成 `{"variant":…,"fields":{…}}` 并原样回来），进来只有 `--in` 与日志。读取器有界：嵌套超过 128 层拒绝，UTF-16 代理对拼成一个字符、半对被拒。

## 日志与续跑

- 日志是每次发火一行 JSON（`seq`、`node`、`op`、`port`、`value`），头部带图的指纹与这次 run 在入口拿到的值（`{"version":3,"graph":…,"in":{…}}`）。`op` 就是节点携带的算子名——一次调用记在它的 def 名下，续跑才拿它和图对上。只记根帧：def 体里发多少次火都只合成一条。`version 2` 的旧日志仍读得进来（`in` 为空）。
- 续跑**重放投递**（`exec::resume`）：逐条重放每个 entry 的「落值 → 标记入参已用 → `collect` 扣批（`n` 从声明读）→ 沿边投递（守卫按当时的值重估）→ 从队列补位」，不重算任何节点。所以一个还压着未取走到达的槽，重放后仍然压着——打断在两次 `collect` 之间的程序能接着拿到它欠的那一批；`batch.score` 截在第 7 条以前是 `ok (0 steps)` 且少一批，现在 `[3,4]` 与整跑一致；测试 `a_journal_cut_between_two_batches_still_owes_the_second` 在截 2 / 4 / 6 条三处钉住「已记下的批 + 续跑产出的批 = 整跑的两批，各一次」。完整日志什么也不做；截断的环从停下的地方接着转。**日志头的版本号会被检查**：写的是 3，读时接受 2 与 3（2 的头里没有 `in`，读成「入口没给值」，这是有意保留的兼容），其余版本拒绝（`` this journal is version 4, and this tool reads versions 2 and 3 ``）；第一行不是头、出现第二个头、有 entry 却没有头（会跳过指纹检查）也各有拒绝语——原来是 `contains_key("version")` 只看键不看值，未来格式会被当成 v3 逐字段读下去。
- **日志是跑完一次写的**（`fs::write`），所以真崩溃什么也不留，`--resume` 今天只能续手截的残片——要让它真能救崩溃，执行器得每发一次火就把 entry 交出来（`trace: bool` 换成回调），那是 `score-core` 的 API 改动，未做；命令行这一侧先补了「路径在开跑前验」（append 打开、不截断已存在的日志），写不了当场退 1，不再等输出印完才报。
- 种子节点要不要再发火，用内核本来就有的判据：种子时记下它的 marks（`marks_of` 与 `next_action` 同一套算法，含「没有值的可选端口跳过」），此后 `fired == marks` 就不再发火，有新值落到它身上才发。`Frame::new` 里的 `settle_seeded` 统一做这件事，def 体帧（参数种子）也走同一条。
- 指纹不同直接拒绝，所以改过的程序不会被拿旧值续跑；`--in` 与头部不一致也拒（换一个入口等于换一次 run 沿用同一段历史）。效果是读回来而不是重做：`rand` 把摇出的数记进日志，续跑接着用那个数。
- 排队有上限：一个槽 1024 个等待值（`collect` 按自己的 `n` 抬到更高），超了报 `the producer runs ahead of its consumer` 并停。last-wins 不做——静默丢值会把速率不匹配藏起来。

## 算子面（裁决）

- 57 个进程内算子（`ops::table` 59 条，减 `param` 与 `input` 两个不是步的播种节点；`match` 是子图语法糖，不在表里）。README 记的就是这个数。
- 罐头折叠保留：`sum` / `count` / `join` / `sort` / `any` / `all` 在原理上都是 `fold` / `sort_by` 的特例，仍各自留名——这个面是「策略的可读面」，不是内核的最小面。
- `not` / `and` / `or` 与表达式里的三种逻辑对齐，但**不短路**：两个入参都到才发火；`and` 左边 false 时节点干脆不发火，下游不跑（同「没被进入的臂很便宜」）。
- 可选入参（`ops::optional`）是比第二个算子名更便宜的办法：`range` 的 `from` / `step` 不接就用默认（`0` / `1`），负步长往下数，步长 0 报错，越过 `i64` 报溢出。`next_action` 遇到「没有值 + 声明为可选」就跳过而不是等，validate 也不要求它有来源。
- `Int` 是 i64，算术全带检查：`add` / `sub` / `mul` / `div` / `mod` / `sum` 溢出或除以零都停止运行并报出算的是什么（`add` overflows: … + …、`div` by zero: 1 / 0），**负数与字面量两端**：负号在实参位置与数字一起读（`-3`），所以 `-9223372036854775808` 写得出来——原来词法器按无符号位解析 `9223372036854775808` 直接报 `bad number`，i64 的最小值在这个语言里无字可写，`abs` / `div` / `mod` 的溢出分支永远走不到；现在溢出数字成为 `Tok::IntOutOfRange(文本)`，由 parser 与符号拼起来读，超界的说清是从哪端掉出去（`is too big: the largest integer is …` / `is too small: …`），`abs` / `div` / `mod` 在最小值上是拒而不是崩（`checked_abs` / `checked_div` / `checked_rem` 原本就在）。顺带：`const N = -5` 现在也认（以前报 needs a literal）。**向零截断**：`div` / `mod` 与机器一致（`-7 / 3` = `-2`、`-7 % 3` = `-1`、`7 % -3` = `1`，余数带被除数的符号），这条以前一字未写，读者会当成非负余数——测试 `division_truncates_toward_zero_and_the_remainder_keeps_the_dividend_sign` 钉住。不回绕——回绕会把悄悄错了的数交给策略，而不带检查的 `+` 在 debug 里 panic、release 里回绕，同一程序两种行为。`abs` 同样检查（`i64::MIN` 报错）。
- 两个节点改了就绪规则：`zip`（两边都有没用过的值才发火，配成对）与 `collect`（攒够 `n` 个才发一次，发出按到达顺序的 list，多出来的留给下一批）。`collect` 没有额外缓冲字段——它数的是「本槽那个还没被用掉的值 + 该槽 backlog 里的队列」。

## 报错

- 位置：解析错误带文件里的原行号（``line 4: expected `:` after `broken``）。行号不是分组下标——空行与纯注释行没有 token，所以 `parse` 并行维护一份 `where_`（每个 token 组的原始 1-based 行号）；`def` 体与容器副本拿的是同一段，体内错误报的是文件行号，外层不再套一层。`Node.line` / `Edge.line` 跟着节点和边走，不进指纹（挪一行不是改图）。
- 运行结束时报出还压着到达的节点（`waiting:` 行，`Run.waiting`）：`collect` 缺几个（`` `collect` has 2 of 5 ``）、`zip` 缺哪一边（`` waiting on `b` ``）。`skipped` 只留给「根本没轮到输入」的节点（分支没走的那一支）——两种情况以前都混在 `skipped` 的计数里，于是「什么都没打印却报 ok」没有解释。
- 实参里写比较（`when: n > 1`、`add(a: n > 1, …)`）报出「条件写在边上」并给出边写法；实参位置没有表达式，这是最常见的第一次误写。
- 运行期失败说清节点与行（`` `big` (line 2): `add` overflows ``），因为名字能 grep 而 `lit_3` 不能。容器体里的失败还要说清是第几个元素（`` `ys` (line 5): `map` on `xs[1]`: `ys/out` (line 3): `to_int` cannot read `x` as an integer ``）——一个模板跑 N 遍，只有下标能指出是哪一遍；下标与入口的 `xs[1]` 同一套 0 起算法。`match` 的臂同理（`` `match` on `A`: … ``，走默认臂时 `` `match` on `B` (the default arm): … ``）——两者都是「多份体里跑了哪一份」。端口名写错时列出它有哪些端口（`ops::port_names`，容器再补体的形参）——端口名错几乎总是笔误。
- 守卫在 validate 里连类型一起查（`ty_of_expr`）：算术要 Int、`&&`/`||`/`!` 要 Bool、比较要同是 Int 或同是 Text，整条条件必须是 Bool；端口类型取 `known_ty` 的锐利版本（`lit` 是 Int，不是签名上的 `Any`），动态类型（`Any` / `Record` / 联合）不判、留给运行时。这两类以前要到运行期才炸，而且不带行号。
- 形状不对时直接给写法：`a condition ends early` 取代 `bad expression at None`（把解析器内部端给读者看）；`p.name` 报「a path is not written with dots」，因为工具自己吐的值就带点路径。
- 重名一律拒：算子、步骤、def、类型、变体、形参、`const`、入口共用一套名字，任何声明或绑定占用已被占用的名字都拒，并说出被谁占着（`def add` 报 `` `add` is already an operator ``，变体被 struct 挡住报 `` `Circle` is already a struct ``）；同一套名字内部的重复同理——同名 `def` / `struct` / `enum` / `const` / 步骤 / 形参、同 struct 里的同名字段、同 enum 里的同名变体。另有同一实参给两遍（含 `match` 的同变体双臂）、形参与出口同名、同一元素同一属性两遍。都在解析期带行号——`struct P { a: Int, a: Text }` 不再被读成「第二个字段赢」然后在调用点报一个看不懂的类型错。
- CLI 的开关两种写法都支持（`--journal <p>` 与 `--journal=<p>`），不认识的开关拒掉而不是当位置参数收下（`--journal=/x` 曾被当成文件路径，日志根本没写），多出来的位置参数也拒；`--help` / `-h` 是唯一「问一句」的形态——印命令、开关、退出码到 stdout 并退出 0（其余照办不了的命令行一律 stderr + 2）；`tests/cli.rs` 用 `CARGO_BIN_EXE_score` 跑真二进制钉住这几条。

## 已知缺口

- 前向引用（def）：整份文件的声明在逐行解析前读完（`read_declarations` 给行号表 `ahead`、签名 `defs`、`struct` / `enum` 的表，以及 `const_lines` / `steps` 的行号），声明行到达时填体而不是报重名（`Decls.pre`）。于是调用、函数体内的调用、`map` 的 `f`、`match` 的臂都可以指向写在下面的 def：容器与臂的**签名检查**（元数、容器额外形参、臂类型一致、`map` 输出类型）全部用表头完成，只有**克隆体**（`subgraph_from`）排到整份文件读完之后（`Decls.pending_subs` → `resolve_pending`，按 `owner` 落回顶层图或某个体里）。运行期判「这是不是算子」问根图（`root.sigs`/`ctors`/`structs`、`ins_of(root,…)`），不问帧的图——帧的图是一个体或一个克隆，只带它被读到时可见的声明（这条同时修好了体内调用后声明 def 报「unknown operator」）。体内构造 struct 时字段取自形参也走 `types::known_ty`：形参类型在 `node_tys`，不在算子表，旧写法会报「`param` has no output `name`」。
- 类型也前向了：`read_declarations` 预读 `struct` / `enum`（`read_struct` / `read_enum` 与主 pass 共用一份读取，主 pass 只做注册与重名检查），所以 `a = A(v: n)` 可以写在 `enum S {…}` 之前，`p = P(n: n)` 可以写在 `struct P` 之前。
- 唯一剩下的顺序约束是值：`const` 与「步」都要写在读到它们的那一行之前。违反时不再是 `unknown node`——预读记下两者的行号（`const_lines` / `steps`），报文说「`n` is a step on line 2, and a step's value is read after it fires: the line that reads it goes below it」/「`K` is a const on line 6, and a const has to be written above the line that reads it」。
- 一个 def 的表头若写错，预读跳过后调用点会报「`{name}` is on line N, but that line does not read as a def header」。
- 手写值（`--in`、日志）走 `journal::value_text` 同一个读器：裸词报「a text is written with quotes」，`3.5` 报「Int and no float」，未知转义报字符本身（`` `\q` is not an escape; a string here has \n \t \r \\ \" and \u ``）——旧写法把内部错误词（`bad number`）当前缀照抄给用户。
- 词法按字符读，不按字节读：名字是 ASCII（字母、数字、`_`），非 ASCII 出现在名字位置报「`数` cannot be part of a name: names are ASCII letters, digits and `_`」并带行号——旧写法把多字节的首字节当 Latin-1 字母，于是 `bad identifier` 连行号都没有；字符串里照旧收整段 UTF-8，文件开头的 BOM 在 `parse` 入口跳过（编码不是程序）。
- okm 查询层只是想法，先不做；okm 源汇与压实也未做。
- 没有 `from_json`，也没有能装下所有动态数据的统一类型（见「类型」），所以 JSON 只在边界进出。
- 自定义装饰器没有注册机制；属性只有 `@doc` / `@tag`，字段上没有。
- 条件永不失败的环（service run）未做；1000 帧、100 万次发火、1024 个排队值是安全网，不是设计目标。
- `match` 不接受类型为 `Any` 的值。
- 环的条件读不到运行期的值：条件比的是「箭头离开的那个节点的端口」对字面量或 `const`，所以 `len(xs)` 这类按数据决定停不停的界写不出来（报文已说清这条规则，不再只说「不是端口」）。要按数据停，得让条件读到别处来的值——候选方案 [100 条件是一次依赖](ideas/100-a-guard-is-a-dependency.md)；在那之前，环只能用常量或字面量收尾，按数据处理用容器（`map` / `fold` / `filter`）。

## 验收总览

```
cargo test
cargo clippy --all-targets -- -D warnings
cargo run -p score-cli -- run examples/sum.score
```
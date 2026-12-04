# 0001 — 方法表：语言不区分算子和工具

**状态**：在用（2026-12-02；2026-12-04 挂起点落地：`Answer::{Value, Pending}` 与 `resume_value` 的机制由 [0016](0016-a-firing-is-not-always-a-value.md) 定，`Instance::answer` 与 journal 的 `Park`/`Answer` 在做这件事）。已落地：方法表、层、glob、deny、fallback、挂起点。**日期**：2026-12-02

设计与动机在 [../ideas/101-a-step-out-of-the-graph.md](../ideas/101-a-step-out-of-the-graph.md)。跨仓的三段：effector `docs/adr/0007-a-carrier-gets-a-table.md`、aura `docs/adr/0055-the-table-is-the-hosts.md`、gravity `docs/adr/0019-gravity-submits-a-job.md`。

## 背景

score 的每一步原先都在语言内部算：算子表封闭，值进 journal，重放不需要第二次正确的计算。这个形状让 run 可审计，也让图碰不到世界。把工具做成算子会让算子表变成注册表；让图只有一头一尾会把编排推回宿主。

第三条路：一个节点写的名字，交给一张**按层叠起来的方法表**去回答。名字是不是"算子"不重要——语言自己不区分。

## 裁决

**裁决 —— 每个名字都交给 `Methods`：一层层问，先匹配先答。语言自己的算子就是最底一层（`Std`）。没有"工具"这个类别，也没有"存在与否"这个问题：表里没有就是表的答案。**

### 1. 出口

```rust
pub trait MethodTable {
    /// 这层提供哪些接口：名字（可以是 glob：`recall`、`http.*`、`*`）、
    /// 参数（名 + 类型 + 可选 + 说明）、返回类型、出端口、描述。
    fn signatures(&self) -> Vec<Interface>;
    /// 回答一次发火：程序写的名字，接到的值
    fn invoke(&self, name: &str, ports: &BTreeMap<&str, Value>) -> Result<Value, String>;
}

pub struct Methods { /* layers, index: Vec<(层, Interface)>, deny */ }
```

声明形状与执行是同一个接口的两半：`signatures()` 是这层"是谁"，`invoke` 是"怎么做"。所以**节点就是方法的接口**——一层的参数名就是端口名，返回类型就是这个节点的出端口类型；`*` 兜底层声明一个空参数的接口，意思是"端口由节点自己说"，与语言一无所知时的 `Dyn` 是同一个东西。

- `Methods::std()` = 语言自己的算子那一层。`run` / `run_from` / `resume` 的默认就是它，所以不带来任何东西的调用方行为和以前一样。
- `.layer(t)` 可以叠任意多次，**按加入顺序问**：先加的遮盖后加的，所以调用方可以把 `std` 放在任何位置，或者覆盖 `len`。
- `.deny(pattern)` 把名字或 glob 标成本表不提供：匹配时跳过，继续往下落（沙箱用）。要彻底禁止，由 fallback 按名拒绝。
- **一层可以由三种载体供给**：进程内 Rust 方法、wasm 模块、进程外 runner（mount）。语言只认名字，选哪一格是部署决定，换载体不动图（[../ideas/110-three-carriers.md](../ideas/110-three-carriers.md)）。

### 2. fallback：不需要 `method_missing` 这个名字

```rust
Methods::new()
    .layer(Network)      // index: ["http.*"]
    .layer(Std)          // index: 全部算子
    .fallback(Aura)      // index: ["*"]
```

`fallback` 只是 `layer` 的糖，语义写在一处：**它答前面都没答的**。它声明的接口通常是单个 `*`、没有参数。之所以不需要一个叫 `method_missing` 的钩子：`invoke` 本来就收到名字，所以"负责剩下的"天然是一个层，而不是层里的一个方法。名字也就不用发明——层叫 fallback，模式是 `*`。

匹配支持 `*`（任意串）与 `?`（一个字符），别的一律按字面。

### 3. 语言不问存在

- 解析接受任何名字（`unknown operator or def` 这条拒绝没有了）：一个调用就是一次方法调用，端口是节点自己写的那几个。
- 校验不查存在，但用得上形状，**两半都用**：`validate_with(&mut g, &methods)` 先 `interface::bind` 把表声明的返回类型写进图并重新推导一遍，再拿声明的参数给节点定端口——所以 `hits = recall(query: 1)` 在声明了 `query: Text` 的表下被拒，`hits` 自己也是 `List<Text>`，它下面那一段跟着被查；没人声明形状的，端口就是节点写的那些，类型 `Dyn`。声明的名字可以是 glob（`http.*`），按图上实际写出的节点展开——和层名匹配用的是同一套 glob。唯一跳过的是入口：`input` 的类型是声明本身，不是推出来的，`bind` 不动它（与 codec 里那条例外同源）。
- 执行时问表：没有层匹配就是表的话——"no method `x` in this table"，run 失败，报文由驱动层加上节点与行号。
- 所以 `score` 内部不处理"工具不存在"：它当作都存在。**调用方才知道工具有没有**：它可以在装载前用 `needs(g)` 对着自己的表检查，发现缺就停、或者对外报错；`score` 对此无感。
- 能恢复就继续：答案回来，run 接着跑；`score` 只是又收到一个值。

### 4. 调用方侧的工具（保留，但不是接缝）

- `needs(g) -> Vec<Needs{op, ports, out}>`：程序要的每个非语言名字、它被接上的端口名、它的出端口。描述，不是声明，解释器从不消费。它扫顶层与 `defs` 里每张体（体是自己的图，不摊平），但**没有类型**：名字与端口是文本的，类型只有 `Interface` 有——两者是同一条回路的两段，`needs` 说"要提供哪些名字"，`Interface` 说"这些名字的形状"。
- `interface::{Param, Interface}` + `to_json_schema()` / `to_tool_calls(&[Interface])`：调用方描述自己带来什么（名字、参数类型、返回、描述），渲染成 JSON Schema 或函数调用形状。库函数，解释器从不读。
- `Value::from_json(&str)` / `to_json()`：非 Rust 宿主交出/收回 JSON 文本。浮点按名拒绝（语言只有整数）。

### 5. 异步：语言不变 async（已落地，2026-12-04）

`MethodTable::invoke` 答 `Answer::{Value, Pending { key }}`；`Pending` 让这一步交一条 `Park` 记录并停在那里，宿主用 `Instance::answer(token, value, …)`（库面）或 `score run --resume <j> --answer <token>=<v>`（命令行面）把值送回来，值落在节点自己的槽上，run 接着走。token 是 `Park` 的 `seq`，所以一份日志能重放出同一次等待而不必再问方法（记录形状与终态见 [0016](0016-a-firing-is-not-always-a-value.md)）。语言不变 async——它是被同步载体嵌入的库，而 run 本来就是带 journal 的状态机，`Pending` 只是多一个**看得见**的状态。宿主自己阻塞（载体在阻塞线程上跑）仍然可以，那是它的选择，不是引擎的要求。

### 6. 接口的导出（2026-12-02 补充）

`Interface` 是这条裁决里「调用方能给什么」的形状，导出的两种写法都在库里：`to_json_schema()`（单个工具定义）与 `to_tool_calls(&[…])`（OpenAI 形状的列表）。每个参数的 `description` 与 `default` 都印出去——带默认值的参数同时不进 `required`，因为「可以省略」与「省略了是什么」是两句话，模型需要后者。

出口有了：`score needs <file>` 把 `needs` 印成 JSON——`[{"op":"recall","ports":["query"],"out":"out"}]`，文本与字节两种输入给同一个答案（`a_caller_reads_the_needs_as_json`、`the_needs_command_says_what_the_program_asks_for`）。`Interface` 那一侧仍是库函数（`to_json_schema` / `to_tool_calls`），没有子命令打印它。两边的对账仍然没有做过：解释器不比，这是调用方的事——现在调用方有左边那一半可读，右边那一半本来就在它手里，对账是它那边的两行代码。

## 后果

- **没有编译期存在性检查**：名字错了在发火时才失败。这是"语言不知道表"的必然，也是调用方用 `needs` 提前查的理由。
- **层顺序是语义**：同一个名字放不同的层就是不同的程序行为。调用方要为此负责，且必须把表连同 journal 一起记住（同一个 run 续跑时用同一张表）。
- **错误文本由表给**：`no method` 是 `Methods` 的话，容器/算子的错误仍是 `ops` 的话，都会被驱动层补上节点与行号。
- **`std` 成为一个可拆的集合**：现在是 `ops::names()` 的一层；要拆成 `std` / `rand` / … 只是多几个层，CLI 按需叠。

## 不做

- 不做 `method_missing` 钩子：fallback 层已经覆盖。
- 不做名称声明的语法（`extern`），不做存在性检查。
- 不做流：一步一值。

## 验收

```
cargo test                    # smoke 186、bytes 3、idioms 6、engine 8、score-core lib 2、nonsense 3、score-cli 29
cargo clippy --all-targets -- -D warnings
```

守护它的六个测试：`a_layer_declares_what_its_steps_carry_and_the_nodes_get_it`（`rand.int` 声明 `Int` → 节点就是 `Int`，下游 `len` 被拒；`http.*` 按图上写出的 `http.get` 展开）；`a_step_inside_a_body_is_still_the_hosts_to_answer`（def 体与容器模板里的名字也进列表——体不是摊平进调用点，它是一张自己的图，叫到它时那些步骤照样要有人答）；`a_step_the_table_lacks_is_the_tables_answer_at_the_firing`（std 没有 `recall` 时按名失败并带节点；死路径上的陌生名字不花代价；叠一层后值继续往下流、一次发火一次调用）；`layers_shadow_each_other_and_the_fallback_takes_the_rest`（`http.*` → 第一层、`len` → std、陌生名字 → `*`、deny 后落空）；`a_declared_interface_types_the_node_that_calls_it`（声明了 `query: Text` 的层让 `recall(query: 1)` 在校验期被拒，同一张图在没声明的表下不吭声）；`a_caller_can_describe_what_it_brings_and_read_json_back`（`needs` → `Interface` → `to_tool_calls`，`from_json` 往返与浮点拒绝）。

CLI 带 `std` 和它上面的一小层 `rand` 集合，没有 `recall`，所以 `examples/bound.score` 在 CLI 里以 "no method `recall`" 失败——这是它的真实行为，在两处语料测试里钉住。

## 相关记录

- [../ideas/101-a-step-out-of-the-graph.md](../ideas/101-a-step-out-of-the-graph.md)：设计与动机。
- effector `docs/adr/0007-a-carrier-gets-a-table.md`：载体把宿主的层接上来。
- aura `docs/adr/0055-the-table-is-the-hosts.md`：宿主把名字变成 booth 调用；查不查归 Job。
- gravity `docs/adr/0019-gravity-submits-a-job.md`：谁写这些程序。
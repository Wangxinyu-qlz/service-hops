# Service Hops · 服务跳转

[下载安装包 / Download](https://github.com/Wangxinyu-qlz/service-hops/releases/latest) · [示例工程 / Demo](demo)

## 概览 / Overview

Service Hops 让你在 OpenIDEA 中沿着请求或消息跳转到另一个服务的源码。打开包含各服务源码的父目录，点击编辑器行号旁的图标，就能按服务名搜索并选择目标。无需启动服务，也无需连接注册中心、网关或消息队列。

Service Hops lets you follow a request or message across services in OpenIDEA. Open the parent folder containing the services’ source code, then click an icon in the editor gutter to search for a destination by service name. You can explore the code without starting the services or connecting to a registry, gateway or message broker.

| 图标 / Icon | 跳转方式 | Where you can jump |
| --- | --- | --- |
| ![Feign](icons/feign.svg) Feign | 在 Java 调用点、Feign 接口声明和服务端实现之间跳转。 | Jump between Java call sites, Feign interface declarations and server implementations. |
| ![HTTP](icons/http.svg) HTTP | 从 Vue、JS、TS 或 Java 请求跳到 Spring 或 FastAPI 处理方法，也可反查调用方。 | Follow a Vue, JS, TS or Java request to a Spring or FastAPI handler, or find callers from the handler. |
| ![RocketMQ](icons/rocketmq.svg) RocketMQ | 在 Topic 相同且 Tag 匹配的生产者和消费者之间双向跳转。 | Navigate between producers and consumers with the same topic and matching tags. |

**试一试 / Try it** · 打开 [demo](demo)，点击 [Checkout.java 第 7 行](demo/gateway/src/main/java/sample/Checkout.java#L7) 旁的蓝色 F，选择 `StockClient.find` 查看接口声明，或选择 `StockController.get` 查看实现。

Open [demo](demo) and click the blue F beside [line 7 of Checkout.java](demo/gateway/src/main/java/sample/Checkout.java#L7). Choose `StockClient.find` for the interface declaration or `StockController.get` for the implementation.

## 使用方法

例如，工程下有 `projects/web`、`projects/order` 和 `projects/stock`，就打开包含 `projects` 的目录。

点击行首图标，可搜索的列表按服务名排列，显示角色、代码位置和路由或消息信息。点击一项或用方向键加回车跳转，Esc 取消。没有图标时可以把光标放到调用或方法名所在行，执行 **Service Hops → 跳转到关联服务**。命令可在按键映射中绑定快捷键。

Java 的 Feign 方法名、实现方法名和 MQ 发送或监听标识也接入了 IDE 的转到定义（常用 Ctrl + 左键，macOS 常用 ⌘ + 左键）。该入口由 IDE 合并语言服务器结果，显示形式取决于键位与宿主。需要按服务挑选或查看前端调用时，使用行首按钮。

## 安装与体验

1. 在 OpenIDEA 的 **设置 → 插件 → 管理插件 → 从插件包文件安装** 选择 `release/xywang.service-hops-0.1.2.oiplugin`。本地开发包未签名。已在 macOS 版 `0.1.63-nightly.20261224` 验证，插件 API 为 1.26。
2. 允许 `project.read` 和 `editor.read`。插件只读当前工程文件和编辑器快照，不申请联网、进程执行或项目写入权限。
3. 打开 [demo](demo) 目录体验。这里的代码是导航样例，省略了框架依赖与业务类型，无需编译。

| 入口 | 预期行为 |
| --- | --- |
| [Checkout.java 第 7 行](demo/gateway/src/main/java/sample/Checkout.java#L7) | 选择 contract 中的 StockClient.find 或 stock 中的 StockController.get |
| [StockController.java 第 7 行](demo/inventory/src/main/java/sample/StockController.java#L7) | 查看 contract、gateway 和 portal 中的接口、Java 调用和 Vue 请求 |
| [OrderEvents.java 第 7 行](demo/orders/src/main/java/sample/OrderEvents.java#L7) | 跳转到 warehouse 的 PaidListener，点监听注解旁的信封可返回 |
| [Stock.vue 第 3 行](demo/portal/Stock.vue#L3) | 从 fetch 跳转到 quality 的 FastAPI 方法 |

## 识别范围

- **服务名**。Java 读取模块下 `application`、`bootstrap` 的 YAML 或 properties 中的 `spring.application.name`，支持常见层级写法和占位符默认值，读取不到时使用源码模块目录名。前端优先使用最近的 package.json 名称。Python 使用含 pyproject.toml 或 requirements.txt 的目录名，或工程下的服务目录。
- **Feign**。从类型、import、方法名和参数个数找声明，再按目标服务、HTTP 动词和规范化路径找实现。支持 Feign path、Spring 类和方法级映射、部分共享接口继承、数组路径和路径参数。已知目标服务时严格区分同路径的其他服务。等参数个数重载无法完整推断类型，可能保留多个目标。未解析占位符、复杂注解或运行时改写可能缺少结果。
- **跨服务 HTTP**。识别常用的 axios、fetch、request、useApiFetch、同一前端服务的 API 对象、部分 Java HTTP 客户端、Spring 与 FastAPI 装饰器。精确路径优先于参数路由。网关改写、动态注册、复杂字符串拼接和 FastAPI 的动态路由前缀无法完整还原。驱动服务等外部依赖需有工作空间内可匹配的源码。
- **RocketMQ**。覆盖常见 RocketMQTemplate、@RocketMQMessageListener、原生 Message 与 subscribe、字面量和部分字符串常量。支持 Topic:Tag、星号及 Tag 并集。对 RocketMqPublisher 和基于 MessageExt 的分发代码，仅在同一服务内匹配相同类型的 topic 工厂表达式。带 ≈ 的表达式是静态线索。SQL92、任意封装和运行时生成的 Topic 无法从源码可靠判定。
- **范围与性能**。图标只表达候选位置。类型索引未就绪或耗时过长时，调用方图标回退到常见命名规则，可能缺失或误标。点击后重新核对工作空间中的源码。查询遵循 IDE 的忽略规则，额外跳过常见构建、依赖和测试目录。宿主单次搜索最多 10,000 条，插件跳过超过 2 MiB 的候选文件，读取候选源码总量控制在 48 MiB。达到限制时行首命令会提示结果可能不完整。

## 从源码构建

需要 Rust（已用 1.97 验证）、WASI Preview 2、curl、tar、shasum 和与宿主匹配的 [OpenIDEA 官方插件 CLI](https://github.com/l0ng-ai/openidea/blob/v0.1.63-nightly.20261224/plugins/README.md)。在此目录执行以下命令。

```sh
rustup target add wasm32-wasip2
scripts/sdk.sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
scripts/build.sh
```

`scripts/sdk.sh` 使用固定提交和 SHA-256 校验官方 SDK，可用 `OPENIDEA_ARCHIVE` 指定相同的本地源码归档。SDK 采用 Apache-2.0 许可证，脚本会解出原始 LICENSE。其他依赖见 Cargo.lock。可用 `OPENIDEA_PLUGIN_CLI` 指定 CLI 路径。构建脚本会执行 Rust 测试、生成 WASM、打包并校验插件。

[宿主测试](tests/host.py) 用单独的临时 home 和 demo 副本加载实际发布包，检查行首按钮、服务顺序、跳转、取消及转到定义。使用 Python 3.11+、blake3 和同版本的 openidea-server。

```sh
python3 -m venv .cache/venv
.cache/venv/bin/python -m pip install blake3
.cache/venv/bin/python tests/host.py /path/to/openidea-server
```

# Service Hops

[简体中文](README.md) · **English**　|　[Download plugin](https://github.com/Wangxinyu-qlz/service-hops/releases/latest)

## Overview

Service Hops lets you follow a request or message across services in OpenIDEA. Open the parent folder containing the services’ source code, then click an icon in the editor gutter to search for a destination by service name. You can explore the code without starting the services or connecting to a registry, gateway or message broker.

| Icon | Where you can jump |
| --- | --- |
| ![Feign](icons/feign.svg) Feign | Jump between Java call sites, Feign interface declarations and server implementations. |
| ![HTTP](icons/http.svg) HTTP | Follow a Vue, JS, TS or Java request to a Spring or FastAPI handler, or find callers from the handler. |
| ![RocketMQ](icons/rocketmq.svg) RocketMQ | Navigate between producers and consumers with the same topic and matching tags. |

Open [demo](demo) and click the blue F beside [line 7 of Checkout.java](demo/gateway/src/main/java/sample/Checkout.java#L7). Choose `StockClient.find` for the interface declaration or `StockController.get` for the implementation.

## Navigating between services

If your workspace contains `projects/web`, `projects/order` and `projects/stock`, open the folder containing `projects` in OpenIDEA.

Click a gutter icon to see a searchable list sorted by service name. Each result shows its role, source location and route or message details. Click a result or use the arrow keys and Enter. Press Esc to cancel. If there’s no icon, place the cursor on the call or method name and run **Service Hops → 跳转到关联服务** (Jump to related service). You can assign a shortcut in Keymap.

**Go to Definition** also works on Java Feign method names, implementation methods and RocketMQ send or listener identifiers. Try Ctrl-click or ⌘-click on macOS. OpenIDEA merges these results with language server results, so the UI and shortcuts depend on your setup. Use the gutter to filter by service or find frontend callers.

## Installation and demo

1. In OpenIDEA, go to **Settings → Plugins → Manage Plugins → Install Plugin from Package File** and select `xywang.service-hops-0.1.3.oiplugin`. Download the package signed by `xywang` from GitHub Releases. Local builds are unsigned by default. It was tested on macOS with OpenIDEA `0.1.63-nightly.20261224` and plugin API 1.26.
2. Allow `project.read` and `editor.read`. Service Hops reads project files and editor snapshots. It requests no network, process execution or project write permissions.
3. Open [demo](demo). These navigation examples omit framework dependencies and application types. You can try them without compiling anything.

| Start here | What to expect |
| --- | --- |
| [Checkout.java, line 7](demo/gateway/src/main/java/sample/Checkout.java#L7) | Choose `StockClient.find` in contract or `StockController.get` in stock. |
| [StockController.java, line 7](demo/inventory/src/main/java/sample/StockController.java#L7) | Find the interface in contract, the Java caller in gateway and the Vue request in portal. |
| [OrderEvents.java, line 7](demo/orders/src/main/java/sample/OrderEvents.java#L7) | Jump to `PaidListener` in warehouse. Click the envelope beside the listener annotation to return. |
| [Stock.vue, line 3](demo/portal/Stock.vue#L3) | Follow the `fetch` call to the FastAPI handler in quality. |

## How matching works

- **Service names** — For Java, the plugin reads `spring.application.name` from the module’s `application` or `bootstrap` YAML or properties files. It supports common nested keys and placeholder defaults, falling back to the source module directory. Frontend projects use the nearest `package.json` name when available. Python projects use the directory containing `pyproject.toml` or `requirements.txt`, or the service folder under the project.
- **Feign** — Types, imports, method names and argument counts identify declarations. The target service, HTTP verb and normalized path identify implementations. Matching covers Feign paths, Spring class and method mappings, some inherited interfaces, path arrays and path parameters. A known target excludes identical routes in other services. Overloads with equal argument counts can yield multiple results. Unresolved placeholders, complex annotations and runtime rewrites can hide matches.
- **HTTP** — Supported patterns include axios, fetch, request, useApiFetch, API objects in the same frontend service, selected Java HTTP clients, Spring mappings and FastAPI decorators. Exact paths take priority over parameterized routes. Gateway rewrites, dynamic registration, complex string construction and dynamic FastAPI prefixes can prevent matches. External services need matching source code in the workspace.
- **RocketMQ** — Common patterns include `RocketMQTemplate`, `@RocketMQMessageListener`, native `Message` and `subscribe`, literals and some string constants. Matching supports `Topic:Tag`, wildcards and tag unions. For `RocketMqPublisher` and `MessageExt` dispatch, only matching topic factory expression types within one service qualify. An ≈ marks a static hint. SQL92 filters, custom wrappers and runtime topics cannot be resolved reliably.
- **Search limits** — Icons mark candidates. If the type index is unavailable or slow, naming conventions can produce missing or misleading caller icons. Clicking an icon checks the workspace source again. Searches respect IDE exclusions and skip common build, dependency and test directories. The host returns up to 10,000 results per search. The plugin skips files over 2 MiB and reads up to 48 MiB of candidate source. The gutter command warns when these limits may have truncated results.

## Build from source

Use Rust (tested with 1.97), WASI Preview 2, curl, tar, shasum and the [official OpenIDEA plugin CLI](https://github.com/l0ng-ai/openidea/blob/v0.1.63-nightly.20261224/plugins/README.md) matching your host. Run these commands from the repository root.

```sh
rustup target add wasm32-wasip2
scripts/sdk.sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
scripts/build.sh
```

`scripts/sdk.sh` verifies a pinned SDK archive with SHA-256. Set `OPENIDEA_ARCHIVE` to use a local copy of the same archive. The script extracts the SDK’s original Apache-2.0 license. See `Cargo.lock` for other dependencies. Set `OPENIDEA_PLUGIN_CLI` to override the CLI path. The build script runs Rust tests, builds the WASM module, packages the plugin and validates it.

The [host test](tests/host.py) loads the actual package in a temporary home with a copy of the demo. It checks gutter icons, service ordering, navigation, cancellation and Go to Definition. Use Python 3.11+, blake3 and a matching openidea-server.

```sh
python3 -m venv .cache/venv
.cache/venv/bin/python -m pip install blake3
.cache/venv/bin/python tests/host.py /path/to/openidea-server
```

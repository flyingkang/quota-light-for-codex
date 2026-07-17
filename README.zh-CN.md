# Quota Light for Codex

[English README](./README.md)

Quota Light for Codex 是一个独立的 macOS 菜单栏应用，用红黄绿灯监控 Codex 的 5 小时和一周使用额度，并可在额度偏低时发送 macOS 通知。

这是一个第三方工具，不隶属于 OpenAI，也未获得 OpenAI 认可、背书或赞助。

## 功能

- 在菜单栏显示 Codex 5 小时额度和一周额度。
- 根据剩余额度显示绿灯、黄灯、红灯。
- 额度进入警告或危险区间时，可发送 macOS 通知。
- 本地优先：通过本机已登录的 Codex CLI 读取结构化额度数据。
- 不收集凭据，不包含分析统计，不包含第三方遥测。

## 工作方式

应用会连接本机 Codex CLI，并运行：

```sh
codex app-server --listen stdio://
```

在 macOS 上，应用会尝试常见 Codex CLI 位置：

- `~/.local/bin/codex`
- `/opt/homebrew/bin/codex`
- `/usr/local/bin/codex`

你也可以在应用设置里手动填写 Codex CLI 路径。

## 系统要求

- macOS 12 或更高版本。
- 本机已安装 Codex CLI。
- Codex CLI 已登录。

## 使用

1. 安装 Codex CLI，并先完成登录。
2. 打开 Quota Light for Codex。
3. 菜单栏会显示类似 `5h 72% · 周 41%` 的状态。
4. 点击菜单栏项目可打开详情面板。
5. 首次使用通知功能时，在应用的提醒设置中点击测试通知，授予 macOS 通知权限。

默认阈值：

- 绿色：剩余额度大于 30%。
- 黄色：剩余额度为 11% 到 30%。
- 红色：剩余额度小于或等于 10%。

如果应用无法连接 Codex CLI、用户未登录、数据缺失或连接中断，总状态会变灰；旧百分比会明确标记为“上次数据”，不会伪装成正常状态。

## Mac App Store 状态

按照当前实现，Quota Light for Codex 暂不适合通过 Mac App Store 分发。

这个应用本质上是一个开发者工具伴侣应用，需要启动用户本机的 Codex CLI，并读取 Mac App Store 沙盒外的位置，例如 Homebrew 目录或 `~/.codex`。Apple 的 Mac App Store 沙盒审核不会授予当前实现所需的临时文件系统例外权限。

如果发布公开二进制版本，建议使用 Developer ID 签名和 notarization 公证，然后通过 GitHub Releases 或项目官网分发。

## 开发

安装依赖：

```sh
pnpm install
```

启动开发模式：

```sh
pnpm tauri dev
```

如果你的 Rust 工具链通过 Homebrew `rustup` 安装，而当前 shell 找不到 Rust，可以先设置：

```sh
export PATH="/opt/homebrew/opt/rustup/bin:$PATH"
```

## 验证

```sh
pnpm check
pnpm build
pnpm test
cd src-tauri
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
```

## 构建

```sh
pnpm tauri build
```

macOS app bundle 会生成在：

```text
src-tauri/target/release/bundle/macos/Quota Light for Codex.app
```

## 隐私

Quota Light for Codex：

- 只在你的 Mac 本机运行。
- 使用你已有的本机 Codex CLI 登录状态。
- 不要求输入或保存 Codex 凭据。
- 不会把额度数据发送给本项目开发者。
- 不包含分析统计或遥测。

## 许可证

MIT License。详见 [LICENSE](./LICENSE)。

# copy-voice

一个多平台 Rust 小工具：当你复制到剪贴板的是文本时，自动进行朗读。

## 功能说明

- 监听系统剪贴板
- 检测到新的非空文本后自动朗读
- 支持通过参数指定朗读语言
- 支持可选切换百度翻译音色（启动参数）
- 支持可选仅朗读非空单行（启动参数）
- 有新剪贴板文本进入时自动停止当前朗读并切换到新文本
- 支持 macOS / Windows / Linux
- 按 `Ctrl+C` 优雅退出

## 平台语音引擎

- macOS: 调用系统 `say`
- Windows: 调用 `PowerShell + System.Speech`
- Linux: 依次尝试 `spd-say`、`espeak-ng`、`espeak`、`festival`

## 环境要求

- 安装 Rust 工具链（推荐使用 rustup）
- Linux 用户需要至少安装一个语音命令（例如 `spd-say` 或 `espeak-ng`）

## 编译说明

在项目根目录执行：

```bash
cargo build --release
```

编译完成后可执行文件位置：

- macOS / Linux: `target/release/copy-voice`
- Windows: `target\\release\\copy-voice.exe`

## 运行说明

开发模式运行：

```bash
cargo run
```

指定语言（示例为日语）：

```bash
cargo run -- --lang ja-JP
```

仅朗读非空单行：

```bash
cargo run -- --single-line-only
```

使用百度翻译语音并切换音色：

```bash
cargo run -- --engine baidu --lang ja-JP --baidu-voice bright
```

也支持短参数：

```bash
cargo run -- -l en-US
```

发布模式运行：

```bash
./target/release/copy-voice
```

Windows 下：

```powershell
.\target\release\copy-voice.exe
```

发布模式指定语言：

```bash
./target/release/copy-voice --lang ja-JP
```

发布模式使用百度音色：

```bash
./target/release/copy-voice --engine baidu --lang ja-JP --baidu-voice soft
```

启动后复制任意文本即可朗读。

## 语言参数说明

- 参数名：`--lang` 或 `-l`
- 推荐格式：`zh-CN`、`en-US`、`ja-JP`
- macOS 会将常用中文与日语代码自动映射为系统常见声音（如 `ja-JP -> Kyoko`）
- Linux 的语言支持受已安装语音引擎和语音包影响

## 启动参数说明

- `--engine <system|baidu>`: 朗读引擎，默认 `system`
- `--baidu-voice <soft|normal|bright>`: 百度音色档位（内部映射到 `spd`）
- `--single-line-only`: 仅朗读非空单行文本

## 常见问题

1. 复制后没有声音

- macOS: 先在终端运行 `say "测试"` 检查系统语音
- Windows: 检查 PowerShell 是否可用
- Linux: 运行 `spd-say "test"` 或 `espeak "test"` 验证语音引擎

2. 重复复制同一段文本不朗读

- 当前版本会去重，避免连续重复播报相同文本

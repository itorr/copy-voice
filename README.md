# copy-voice

一个多平台 Rust 小工具：当你复制到剪贴板的是文本时，自动进行朗读。

## 功能说明

- 托盘常驻，菜单控制全部功能
- 新剪贴板文本进入时，自动停止当前朗读并切换
- 语言切换：中文 / 英文 / 日语 / 粤语
- 朗读引擎切换：系统 / 百度翻译
- 选项切换：仅朗读单行、开机启动
- 打开网页入口：`https://copy-voice.magiconch.com/?from=shell`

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

发布模式运行：

```bash
./target/release/copy-voice
```

Windows 下：

```powershell
.\target\release\copy-voice.exe
```

启动后通过托盘菜单选择语言、引擎和选项。

## 菜单结构

- 复制朗读（打开网页）
- ----
- 语言选择（可勾选，互斥单选）：中文 / 英文 / 日语 / 粤语
- 选项（可勾选）：仅朗读单行、开机启动
- 朗读引擎（可勾选，互斥单选）：系统 / 百度翻译
- ----
- 重启服务
- ----
- 退出

## 配置文件

- 配置文件名：`copy-voice.config.json`
- 保存位置：程序同目录（可执行文件所在目录）
- 持久化内容：语言、朗读引擎、仅朗读单行
- 不持久化内容：开机启动

开机启动通过系统机制管理：

- Windows: 当前用户注册表项
- macOS: LaunchAgent

## 常见问题

1. 复制后没有声音

- macOS: 先在终端运行 `say "测试"` 检查系统语音
- Windows: 检查 PowerShell 是否可用
- Linux: 运行 `spd-say "test"` 或 `espeak "test"` 验证语音引擎

2. 重复复制同一段文本不朗读

- 当前版本会去重，避免连续重复播报相同文本

## 软件主页

- 前端工程目录：`html`
- 技术栈：Vite + 原生 HTML/CSS/JS
- 页面功能：自动读取 GitHub 最新 Release 附件并展示下载按钮

本地运行前端：

```bash
cd html
npm install
npm run dev
```

本地打包前端：

```bash
cd html
npm run build
```

## 自动化流程

- Rust 自动编译检查：`.github/workflows/ci.yml`
- 前端自动打包检查：`.github/workflows/ci.yml`
- 打标签自动构建并发布二进制：`.github/workflows/release.yml`
- 推送 `main` 自动部署 Cloudflare Pages：`.github/workflows/pages.yml`

### Cloudflare Pages 需要配置的 GitHub Secrets

- `CLOUDFLARE_API_TOKEN`
- `CLOUDFLARE_ACCOUNT_ID`

项目名当前固定为：`copy-voice`。

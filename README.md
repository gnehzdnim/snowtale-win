# SnowTale for Windows

[![Windows 10/11 x64](https://img.shields.io/badge/Windows-10%2F11%20x64-0078D6?logo=windows&logoColor=white)](https://github.com/gnehzdnim/snowtale-win/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE-SnowTale.md)
[![Latest release](https://img.shields.io/github/v/release/gnehzdnim/snowtale-win?label=release)](https://github.com/gnehzdnim/snowtale-win/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/gnehzdnim/snowtale-win/total)](https://github.com/gnehzdnim/snowtale-win/releases)

**下载最新版**：[GitHub Releases](https://github.com/gnehzdnim/snowtale-win/releases/latest)

## 效果预览

![SnowTale for Windows 运行效果](docs/screenshot.png)

> **原版是一个 macOS 桌面下雪应用。**
> SnowTale 由 [Shi Yike 与 SnowTale Contributors](https://github.com/zeyu-snowtale/SnowTale)
> 开发，运行在 macOS 上，代码以 MIT 协议开源。
>
> 本仓库是**基于原项目源码制作的 Windows 版本**（社区/个人移植，非官方），
> 使用 Rust + DirectComposition/Direct2D 重写了平台层与渲染层，
> 保留原版的视觉设计、物理参数与交互思路。原项目：
> <https://github.com/zeyu-snowtale/SnowTale>

## 功能

- 透明、点击穿透、始终置顶的桌面覆盖层（覆盖工作区，可切换整屏）
- 500 片三层景深雪花（默认，可用 `--count` 调整），带风向摆动
- 普通窗口顶部与任务栏上沿积雪；快速拖动窗口会把积雪震落
- 雪球：鼠标沿雪带移动即可滚动雪球，雪球会收集积雪变大、互相推挤、
  从窗口边缘滚落；可以按住抓起、甩出，三只雪球会叠成戴帽子围巾的雪人
- 屏幕顶部与窗口上沿的圣诞彩灯串（会闪烁，鼠标靠近变亮）
- 地面左右两棵圣诞树，点击会摇晃并掉下可点击收集的礼物
- 偶尔划过的流星；圣诞老人雪橇定时横穿天空并投下礼物
- 自动铲雪车会沿雪最厚的窗口行驶、把积雪推成雪浪
- 四位桌面伙伴（小狗、企鹅、小麋鹿、姜饼人）沿底部雪面行走，
  可以抓起拖动，松手后撑降落伞缓缓落下
- 托盘图标、Ctrl+Alt+Q 退出、空闲自动降帧
- 从 v0.1.2 起支持自动检查 GitHub Releases，确认后下载、校验 SHA-256 并重启更新

## 使用

双击 `snowtale-win.exe` 即可，无需安装。只支持 64 位 Windows 10 / 11；不依赖
VC++ 运行库、MinGW 运行库或 WebView2。多显示器与高 DPI 已支持；设置暂时
不会持久化（每次启动用默认值）。

| 操作 | 说明 |
|---|---|
| Ctrl+Alt+Q | 退出 |
| 托盘 ❄ 左键 | 暂停 / 继续 |
| 托盘 ❄ 右键 | 菜单（退出等） |
| 鼠标沿窗口顶部雪带左右移动 | 滚出雪球、收集积雪 |
| 按住雪球拖动 / 松开 | 抓取 / 抛掷 |
| 点击礼物 | 收集 |
| 点击圣诞树 | 摇树，掉礼物 |
| 按住伙伴拖动 | 抓起伙伴，松手撑伞降落 |

> 托盘图标可能默认收在任务栏右侧的 “^” 溢出区里，把它拖到常显区域即可。
> Release 版本默认不写日志；需要排查问题时加 `--log`，日志写到
> `%LOCALAPPDATA%\SnowTale\snowtale.log`。Debug 构建始终在 exe 同目录写 `snowtale.log`。

## 更新

- 从 v0.1.2 起，Release 版本会在启动约 5 秒后检查 GitHub Releases，之后每 24 小时一次；
  托盘右键菜单里也有“检查更新”。
- 发现新版本后先提示，用户确认后才下载；下载期间会显示置顶进度窗和托盘状态，
  完成后校验 SHA-256，再替换并自动重启。重启后会提示已更新到的版本。
- Release 使用固定文件名 `SnowTale-Windows-x64.exe`；从旧版 `SnowTale-Windows-vX.Y.Z-x64.exe`
  更新上来时会自动改成固定文件名（如有指向旧文件名的快捷方式/固定项需重新创建一次）。
- 只从 GitHub Releases（HTTPS）下载，校验值来自 Release 资源。当前构建**未做代码签名**，
  SmartScreen 可能提示“未知发布者”。
- 不需要联网检查时，用 `--no-update` 启动即可完全关闭。
- v0.1.1 及更早版本没有更新器，需要手动安装一次 v0.1.2，之后才能自动更新。

## 测试环境

本版本在这台机器上完成开发与实测，下面的性能数据均来自它：

| 项目 | 配置 |
|---|---|
| 系统 | Windows 11 家庭中文版（10.0.26300，64 位） |
| CPU | AMD Ryzen AI 9 H 365 |
| 显卡 | AMD Radeon 880M（核显） |
| 内存 | 32 GB |
| 屏幕 | 2880×1800 主屏 + 1920×1080 副屏 |
| 实测 | 1000 片雪、60fps 目标：约 58–59 fps；CPU 约 10–30%（单核，彩灯密集时可达 40%）；GPU 3D 约 5–17%；内存约 50 MB |

## 构建

需要 Rust 工具链（`rustup`，GNU 目标）和 MinGW-w64 的 binutils：

```
cargo build --release --bin snowtale-win
```

或者直接双击 `build.bat`。产物为 `target/release/snowtale-win.exe`。

## 调试参数

| 参数 | 说明 |
|---|---|
| `--seconds N` | N 秒后自动退出（自测用） |
| `--count N` | 雪花数量（默认 500） |
| `--fps N` | 目标帧率（默认 60） |
| `--small` | 只在小窗口里渲染（调试用） |
| `--full` | 覆盖整个显示器（含任务栏），默认只覆盖工作区 |
| `--clear-only` / `--red` | 只清屏 / 纯红测试帧 |
| `--no-update` | 关闭自动更新检查 |
| `--stats` | 显示左上角 FPS/CPU/GPU/内存（Debug 构建默认开启，`--no-stats` 关闭） |
| `--log` | 写日志到 `%LOCALAPPDATA%\SnowTale\snowtale.log`（Release 默认关闭） |

## 代码结构

| 文件 | 作用 |
|---|---|
| `src/main.rs` | 窗口、托盘、热键、鼠标钩子线程、主循环 |
| `src/render.rs` | D3D11/D2D/DComp 合成与全部绘制 |
| `src/snow.rs` | 雪花模拟与落到雪面的判定 |
| `src/windows.rs` | 窗口枚举、窗口顶部雪堆、地面雪堆、遮挡 |
| `src/balls.rs` | 雪球滚动 / 下落 / 堆叠 |
| `src/stats.rs` | FPS、进程 CPU/内存、PDH GPU 占用 |
| `src/tray.rs` | 托盘图标、气泡与提示文本 |
| `src/update/` | 更新检查、WinHTTP 下载、SHA-256、替换重启 |
| `src/single_instance.rs` | 单实例互斥量（更新重启时等待旧进程退出） |
| `src/bin/update_server.rs` | 本地更新测试服务器（开发用） |

> **重要**：`Surface::new` 里 DirectComposition/Direct2D 的初始化顺序不能随意调整。
> 如果在合成目标接好之前创建 D2D 设备/目标，`Present` 会返回成功但画面永远不显示。

## 已知限制 / 待办

- 性能：60fps 下 CPU 占用约 20–45%（单核），主要来自彩灯与大量小图元绘制，待统一优化
- 尚未移植：原版的八音盒/音乐、控制面板、屏保、开机自启、安装包
- 桌面伙伴目前 4 位（原版 6 位），暂无雪球炮/爬窗等 AI
- 铲雪车目前 1 种外观（原版 4 种）
- 整屏（含任务栏）覆盖与多屏需要在 `--full` 下进一步验证

## 许可与致谢

- 原项目 **SnowTale**：MIT License，Copyright (c) 2026 Shi Yike & SnowTale Contributors。
  完整许可见 [LICENSE-SnowTale.md](LICENSE-SnowTale.md)。
- 本 Windows 移植基于原项目源码，遵循同一 MIT 许可，并保留上述版权与许可声明。
- 原项目内置的 5 首 Kevin MacLeod（<https://incompetech.com/>）CC BY 4.0 音乐
  **尚未移植进本版本**；如果后续加入音频，必须保留作者署名与 CC BY 4.0 链接。

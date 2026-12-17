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

- 透明、点击穿透、始终置顶的桌面覆盖层（覆盖工作区，`--full` 可覆盖整个显示器）；支持多显示器与高 DPI
- 雪景：
  - 默认 500 片三层景深雪花（可用 `--count` 或设置面板调整），柔光雪粒与冰晶雪花混合，带闪烁、落地暖金微光、高度透视衰减和自然阵风
  - 雪花会被普通窗口遮挡，在最大化/全屏背景窗口上方继续飘落
  - 窗口顶部、任务栏上沿/地面三层积雪（月光蓝阴影 + 暖白雪体 + 金色高光边），支持雪堆坍塌、圆角收边与地面雪丘；快速拖动窗口会震落积雪
- 雪球与雪人：鼠标沿雪带移动滚出雪球，收集积雪变大、互相推挤、从窗口边缘滚落；可抓起甩出、整只拖动雪人；三只雪球叠成戴帽子围巾的雪人；落地会溅成雪堆
- 桌面伙伴（4 位：小狗、企鹅、小麋鹿、姜饼人，每位可调 0–3 只）：
  - 果冻拖拽、松手撑降落伞；拖动甩到屏幕边缘会吸附侧壁攀爬
  - 在窗口顶部与地面之间爬圣诞梯子
  - 散步、发呆、扔雪球、堆雪人；靠近鼠标会互动，会躲避铲雪车
  - 与圣诞树、雪人、礼物和其他伙伴互动；偶尔发射雪球大炮
- 圣诞树：拖到窗口顶部或放在地面；伙伴会把礼物挂到树上，树随礼物长大，挂满 9 个会抖落礼盒；三连点有金星彩蛋
- 礼物与圣诞老人：礼物有 4 种配色、旋转弹跳，点击拆出小奖品；圣诞老人双向飞过天空并按间隔投放礼物
- 彩灯：屏幕顶部与窗口上沿的 4 套配色圣诞彩灯，可调闪烁速度，鼠标靠近变亮
- 铲雪车：积雪满度或定时自动出动，也可手动“立即铲雪”；同时清理地面与所有积雪窗口，有 4 种涂装，会把路径上的雪球推走并推起雪浪
- 设置面板（覆盖层内，带滑块/开关/配色/快捷动作）与托盘菜单（菜单打开时动画仍继续）；设置和每日落雪/雪人/铲雪统计会保存
- 原生全屏应用识别（可在其上方只保留飘雪或完全隐藏）、睡眠/锁屏暂停渲染、省电模式、空闲自动降帧、开机自启
- 从 v0.1.2 起支持自动检查 GitHub Releases，确认后下载、校验 SHA-256 并重启更新

## 使用

双击 `snowtale-win.exe` 即可，无需安装。只支持 64 位 Windows 10 / 11；不依赖
VC++ 运行库、MinGW 运行库或 WebView2。

| 操作 | 说明 |
|---|---|
| Ctrl+Alt+Q | 退出 |
| 托盘 ❄ 左键 | 暂停 / 继续 |
| 托盘 ❄ 右键 | 菜单（设置面板、快捷动作、各项开关、开机自启、检查更新、退出） |
| 设置面板 / 启动参数 `--panel` | 调整天气、积雪、彩灯、玩法、铲雪车、伙伴数量等 |
| 鼠标沿窗口顶部雪带左右移动 | 滚出雪球、收集积雪 |
| 按住雪球拖动 / 松开 | 抓取 / 抛掷（可整只拖走雪人） |
| 点击礼物 | 拆开并收集 |
| 点击圣诞树 / 按住拖动 | 摇晃圣诞树 / 把树拖到窗口顶部或地面 |
| 点击伙伴 / 按住拖动 | 触发跳跃、弹跳、扔雪球等反应 / 抓起伙伴（拖到屏幕边缘可吸墙） |

> 托盘图标可能默认收在任务栏右侧的 “^” 溢出区里，把它拖到常显区域即可。
> Release 版本默认不写日志；需要排查问题时加 `--log`，日志写到
> `%LOCALAPPDATA%\SnowTale\snowtale.log`。Debug 构建始终在 exe 同目录写 `snowtale.log`。

### 设置与统计

- 设置保存在 `%LOCALAPPDATA%\SnowTale\settings.ini`，每日统计保存在同目录 `stats.ini`；
  面板里的修改会立即保存并生效。
- 托盘菜单“设置面板”或启动参数 `--panel` 可打开覆盖层内设置面板；点击面板外、右上角 ✕
  或在托盘菜单里再次操作即可收起。
- 托盘菜单里的“开机自启”写入当前用户注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`。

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

本版本在这台机器上完成开发与实测，下面的性能数据来自开发时的观察值：

| 项目 | 配置 |
|---|---|
| 系统 | Windows 11 家庭中文版（10.0.26300，64 位） |
| CPU | AMD Ryzen AI 9 H 365 |
| 显卡 | AMD Radeon 880M（核显） |
| 内存 | 32 GB |
| 屏幕 | 2880×1800 主屏 + 1920×1080 副屏 |
| 实测 | 默认 500 片雪、活跃使用时通常约 58–60 fps；CPU 随场景变化约 10–40%（单核）；双屏运行时内存约 90–110 MB |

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
| `--count N` | 雪花数量（默认 500；命令行指定时临时覆盖设置值） |
| `--fps N` | 目标帧率（默认 60） |
| `--small` | 只在小窗口里渲染（调试用） |
| `--full` | 覆盖整个显示器（含任务栏），默认只覆盖工作区 |
| `--clear-only` / `--red` | 只清屏 / 纯红测试帧 |
| `--no-update` | 关闭自动更新检查 |
| `--stats` | 显示左上角 FPS/CPU/GPU/内存（Debug 构建默认开启，`--no-stats` 关闭） |
| `--panel` | 启动时打开设置面板 |
| `--log` | 写日志到 `%LOCALAPPDATA%\SnowTale\snowtale.log`（Release 默认关闭） |

## 代码结构

| 文件 | 作用 |
|---|---|
| `src/main.rs` | 窗口、托盘、热键、鼠标钩子线程、主循环、全屏/睡眠/锁屏消息处理 |
| `src/render.rs` | D3D11/D2D/DComp 合成、雪堆/雪花/雪球/伙伴/圣诞树/礼物/铲雪车与设置面板绘制 |
| `src/config.rs` | 设置与每日统计的结构、INI 持久化 |
| `src/snow.rs` | 雪花模拟、分层参数、风场与落雪判定 |
| `src/windows.rs` | 窗口枚举、窗口顶部/地面雪堆、遮挡、铲雪清扫、全屏检测 |
| `src/balls.rs` | 雪球滚动 / 下落 / 碎裂 / 堆叠与雪人合成 |
| `src/stats.rs` | FPS、进程 CPU/内存、PDH GPU 占用 |
| `src/tray.rs` | 托盘图标、气泡与提示文本 |
| `src/update/` | 更新检查、WinHTTP 下载、SHA-256、替换重启 |
| `src/single_instance.rs` | 单实例互斥量（更新重启时等待旧进程退出） |
| `src/bin/update_server.rs` | 本地更新测试服务器（开发用） |

> **重要**：`Surface::new` 里 DirectComposition/Direct2D 的初始化顺序不能随意调整。
> 如果在合成目标接好之前创建 D2D 设备/目标，`Present` 会返回成功但画面永远不显示。

## 已知限制 / 待办

- 尚未移植：原版音乐/八音盒（本项目不加音乐）、木屋实景屏保、部分彩灯触摸摆动光尘、安装包
- 桌面伙伴目前 4 位（原版 6 位，新增角色待素材），部分动作动画比原版简化
- 尚未专门跟踪 Windows 任务栏（类似原版 Dock 的独立积雪表面/悬停震落）
- 运行时插拔显示器或修改缩放/分辨率后需要重启以重建覆盖层
- 设置面板为轻量 D2D 实现，暂不支持 Esc 收起，视觉上比原版 Bento 面板简化
- 兼容性与性能细节仍在持续验证中

## 许可与致谢

- 原项目 **SnowTale**：MIT License，Copyright (c) 2026 Shi Yike & SnowTale Contributors。
  完整许可见 [LICENSE-SnowTale.md](LICENSE-SnowTale.md)。
- 本 Windows 移植基于原项目源码，遵循同一 MIT 许可，并保留上述版权与许可声明。
- 原项目内置的 5 首 Kevin MacLeod（<https://incompetech.com/>）CC BY 4.0 音乐
  **尚未移植进本版本**；如果后续加入音频，必须保留作者署名与 CC BY 4.0 链接。

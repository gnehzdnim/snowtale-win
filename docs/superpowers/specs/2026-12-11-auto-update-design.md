# SnowTale for Windows — 更新检查与一键更新设计

日期：2026-12-11
状态：待评审
范围：`snowtale-win` 绿色单 exe 版本的更新检查与应用内更新

## 1. 意图

当前用户从 GitHub Releases 手动下载 `SnowTale-Windows-vX.Y.Z-x64.exe` 并替换旧文件。
本功能让程序自己发现新版本，并在用户确认后完成下载、校验和替换重启，同时保持：

- 单个 exe、无安装器、无 VC++/WebView2 等额外运行时依赖；
- 发布体积继续控制在 1 MiB 以内（当前约 818 KiB）；
- 不引入 reqwest/rustls/serde 等重量级依赖；
- 任何情况下都不静默安装。

原版 macOS 项目未提供可复用的更新机制；这是 Windows 移植版自己的发布流程。

## 2. 目标 / 非目标

**目标**

- 启动后非阻塞地检查 GitHub 最新正式 Release，比较版本号。
- 发现新版本时通过托盘提示；用户确认后下载并校验 SHA-256。
- 校验通过后替换当前 exe 并自动重启到新版本；失败时保留旧版本并给出可操作提示。
- 任何失败都能回退为“打开发布页手动下载”。
- 版本号在 `Cargo.toml`、Git tag、exe 的 VERSIONINFO 三处一致。

**非目标**

- 不做安装器、MSIX、Squirrel、WinSparkle 或自动后台静默更新。
- 不做增量补丁、灰度/多通道、自动回滚 UI。
- 不申请 UAC 提权；没有写权限就回退到手动下载。
- 本版不做代码签名校验（没有 Authenticode 证书）。
- 不发送任何遥测；联网只请求 GitHub API 和 release 资源。

**反目标（即使能用也算失败）**

- 未经用户确认就下载并执行新 exe。
- 在哈希缺失/不匹配时仍执行新 exe。
- 为了更新而把程序拆成安装版或引入运行时 DLL。
- 更新后出现双实例、热键失效或托盘图标异常。

## 3. 约束

- Windows 10/11 x64，GNU 工具链；`windows` crate 0.101 且按 API 逐项开启 feature。
- Release 构建无控制台（`windows_subsystem = "windows"`），诊断只能靠 `snowtale.log`。
- 现有单实例命名互斥量 `Local\SnowTaleWin.SingleInstance` 会一直持有到进程退出。
- 当前发布流程是手工的：`build.bat` 构建，手工上传 exe 到 GitHub Release。
- 仓库目前没有自动化测试；本功能会为纯函数补单元测试。
- 用户工作区规则：没有明确许可不得提交代码。

## 4. 方案选择

考虑过三条路线：

- **A. 只检查并跳转发布页**：最轻，但用户仍需手动下载替换，体验不够。
- **B. 检查 + 应用内下载校验 + 替换重启**：WinHTTP/BCrypt 都是系统自带，单 exe 体积
  基本不变；能实现“一键更新”。**已选此方案**，A 作为失败回退。
- **C. 现成更新框架**：`self_update` 会引入 reqwest/rustls，WinSparkle 要带 DLL，MSIX 要改
  打包与证书；与“轻量、绿色 exe”冲突，放弃。

## 5. 安全模型（无代码签名）

- 信任根是 GitHub 的 HTTPS 与仓库控制权。
- **已知风险**：如果 GitHub 账号或仓库被攻破，攻击者可以发布版本号更高的恶意 Release，
  已安装用户会在确认后下载并运行它。HTTPS 与 SHA-256 都不能防住这种情况，因为哈希同样
  来自被控制的一方；它们只能防传输损坏和中间人。
- 缓解措施：
  - 绝不静默安装；对话框必须展示当前版本、目标版本，并要求用户点击“下载并安装”。
  - 哈希必须存在且匹配；缺失时禁用自动安装，只打开发布页。
  - 下载大小必须与 API 报告的 `size` 一致，并限制在 8 MiB 以内。
  - 只写入固定的用户目录和 exe 所在目录，不经过 shell，不用 `cmd.exe` 拼接命令。
  - 运营侧建议：GitHub 开启 2FA/Passkey，发布后启用 immutable releases，不覆盖已发布资源。
- 未来若有 Authenticode 证书：在 `install()` 执行前增加 `WinVerifyTrust` 并固定发布者，
  校验失败则拒绝安装。本设计预留该步骤，不实现。
- 隐私：自动检查会向 `api.github.com` 暴露 IP；`--no-update` 可完全关闭联网。

## 6. 版本标识

- `Cargo.toml` 的 `version` 是唯一版本来源；发布 tag 必须为 `v{version}`。
- **首个带更新器的版本为 `0.1.2`**：`Cargo.toml` 从 `0.1.0` 改为 `0.1.2`，VERSIONINFO 和
  tag 都是 `v0.1.2`。`v0.1.1` 的 Release 与资源保持原样，不覆盖、不删除。
- 现有 `v0.1.1` 用户不会自动获得更新器，需要手动下载安装一次 `v0.1.2`；从 `v0.1.3` 起才能
  走自动更新。
- 代码中使用 `env!("CARGO_PKG_VERSION")`。
- `build.rs` 读取 `app.rc`，把版本占位符替换为 `CARGO_PKG_VERSION` 的数字分量，写入
  `OUT_DIR` 后交给 `embed-resource` 编译；保持 resource id 1 的图标不变。生成的
  `VERSIONINFO` 使用 `major,minor,patch,0`，字符串版本保留完整版本号。
- 版本比较只接受 `^v?\d+\.\d+\.\d+$`；其他 tag（预发布、日期 tag）忽略。
  `releases/latest` 本身不返回 draft/prerelease，符合需要。

## 7. 检查流程

新增 `src/update.rs`，由 `lib.rs` 导出，便于测试。

- 端：`GET https://api.github.com/repos/gnehzdnim/snowtale-win/releases/latest`
- 头：`User-Agent: SnowTale-Windows/<version>`、`Accept: application/vnd.github+json`、
  `X-GitHub-Api-Version: 2022-11-28`
- **检查、下载、哈希校验全部在同一个后台工作线程完成**；主线程只负责弹框、更新托盘和
  执行替换/重启。渲染循环任何时候都不做网络或磁盘大 I/O。
- 后台线程通过 `AtomicU32` 发布下载进度，通过 `PostMessageW(WM_APP + 2)` 通知主线程状态
  变化；主线程每帧最多读取一次进度并刷新托盘提示（限频约 1 次/秒）。
- 退出时设置 `AtomicBool` 取消标志；工作线程在下一个读/写块检查并清理 `.part`。进程直接
  退出时允许残留 `.part`，由下次启动的清理逻辑处理。
- 超时：连接 5s，接收 10s。响应体上限 256 KiB。工作线程不 join，避免退出被网络卡住。
- 从 JSON 中提取：
  - `tag_name`
  - `assets` 中名称匹配 `SnowTale-Windows-<tag>-x64.exe` 的资源；找不到时取第一个以
    `-x64.exe` 结尾的资源
  - 该资源的 `browser_download_url`、`size`、`digest`（`sha256:<hex>`）
- 哈希来源优先级：
  1. 资源的 `digest`；
  2. 同一 Release 中的 `SHA256SUMS` 资源（按文件名找对应行）；
  3. 都没有 → 不自动安装，只允许打开发布页。
- JSON 解析是手写的小型扫描器，不引入 serde；按对象边界提取字段，容忍字段顺序变化。
  用固定 fixture 做单元测试。
- 调度：
  - Release 构建启动约 5 秒后检查一次，之后每 24 小时一次（内存计时，不持久化）。
  - Debug 构建不自动检查，避免开发时联网；仍可从托盘手动检查。
  - `--seconds` 自测模式不自动检查；`--no-update` 完全关闭。
  - 托盘菜单新增“检查更新”。
- 线程结果通过 `PostMessageW(WM_APP + 2)` 回到主线程；共享 `Mutex<UpdateEvent>` 保存
  版本、下载地址、哈希、错误原因。该消息在两次帧之间由消息泵处理，不会与 `App` 借用冲突。
- 事件类型：`Available`、`UpToDate`、`Failed(String)`。自动检查失败只写日志；用户手动
  检查失败才弹提示。

## 8. 用户交互

- 自动检查发现新版本：
  - 托盘气泡：`发现新版本 vX.Y.Z（当前 vA.B.C）`；
  - 托盘右键菜单出现 `下载并安装更新 vX.Y.Z`。
- 点击气泡或菜单项后弹出原生 `MessageBoxW`（v1 不写自定义窗口）：
  - 文案说明来源是 GitHub Releases、构建未签名，以及“安装后会重启 SnowTale”；
  - 是 = 下载并安装；否 = 打开发布页；取消 = 稍后。
- 用户点“是”后对话框**立即关闭**，下载在后台线程进行；主线程继续渲染，托盘提示改为
  `正在下载更新 42%…`（`NIM_MODIFY`，约每秒刷新一次）。整个传输期间没有模态窗口。
- 下载与校验成功后，托盘气泡提示“更新已就绪，正在重启…”，随后替换并重启；
  因为安装确认时已经告知会重启，不再二次询问。程序没有未保存的用户数据。
- 任何失败（网络、哈希、权限、文件占用）：
  - 保持当前版本继续运行；
  - 写 `snowtale.log`；
  - 用户主动触发时弹框说明原因，并提供“打开发布页”。
- 手动检查且已是最新：弹一句“已是最新版本 vA.B.C”。

## 9. 下载与校验

- 目录：`%LOCALAPPDATA%\SnowTale\updates\`，`create_dir_all` 创建。
- 临时文件固定命名：`SnowTale-Windows-<version>-x64.exe.part`；校验通过后去掉 `.part`。
- WinHTTP GET `browser_download_url`，允许 HTTPS→HTTPS 重定向（GitHub 会跳到
  `objects.githubusercontent.com`）。
- 流式写入；每读到一块就更新 SHA-256（CNG `BCrypt`），同时累计字节数。
- 完成后校验：
  - 字节数与 API 的 `size` 一致；
  - SHA-256 十六进制与预期一致（忽略大小写）；
  - 文件头是 `MZ`；
  - 任一不满足：删除 `.part`，报错，不执行。
- 校验通过后把文件重命名为最终名。重复点击更新时复用已下载且哈希仍匹配的文件。

## 10. 替换与重启

当前进程不能删除自己，但 Windows 允许重命名正在运行的 exe（`std::fs::rename` 在
Windows 上使用 `MoveFileExW` + `MOVEFILE_REPLACE_EXISTING`）。

步骤：

1. 记录当前 exe 路径（`std::env::current_exe()`）和目录。
2. 把校验后的文件复制到 exe 同目录的 `snowtale-win.exe.new`（跨卷也能工作；也顺带验证
   目录可写）。
3. 把当前 exe 重命名为 `snowtale-win.exe.old`；遇到共享冲突重试约 10 次 × 50 ms。
4. 把 `.new` 重命名为正式 exe 路径。失败则把 `.old` 改回去并报错。
5. **先**用 `std::process::Command` 启动新 exe（此时界面还在，失败可以报错）：
   - 参数 = 原命令行参数（去掉 `--after-update`）再加 `--after-update`；
   - 工作目录 = exe 目录；
   - 不经过 shell。
6. 启动成功后，再正常走 `App::shutdown()`（移除托盘、销毁窗口、停止 hook）并退出。
   新进程在启动时等待单实例互斥量释放（见 §11）。

失败矩阵：

| 失败点 | 处理 |
|---|---|
| 复制 `.new`、重命名 exe 失败 | 当前版本不动；删除 `.new`；提示“已下载到 `<路径>`，请手动替换或打开发布页” |
| 放入新 exe 后启动新进程失败 | 尝试回滚：删除新 exe、把 `.old` 改回原名；回滚成功则提示错误并继续运行旧版本 |
| 回滚也失败 | 提示两个文件的完整路径和“把 `.old` 改回 `snowtale-win.exe`”的手工恢复步骤；保留 `.old`，不删除任何文件 |
| 用户关闭提示框 | 程序继续以当前版本运行，状态回到“可更新” |

任何情况下都不申请 UAC。

回滚与清理：

- `snowtale-win.exe.old` 在新版本成功运行约 10 秒后删除；启动早期保留，作为手工回滚副本。
- 如果新版本启动即崩溃，`.old` 仍在，用户可手工恢复；日志记录替换路径。
- 启动时清理 `%LOCALAPPDATA%\SnowTale\updates` 里超过 7 天的 `.part`/旧版本文件。

## 11. 重启握手与单实例

- `main()` 增加 `--after-update`。存在该参数时，在单实例检查之前循环尝试获取
  `Local\SnowTaleWin.SingleInstance`，每 100 ms 一次，最多 15 秒，等待旧进程退出。
- 获取成功后再照常初始化；本次启动跳过自动更新检查，避免“更新完立刻又检查”。
- 15 秒仍拿不到互斥量：弹框说明“旧版 SnowTale 仍在运行，新版本已就位，将在下次启动时
  生效”，写日志后退出。磁盘上的新 exe 保留，不覆盖、不回滚。
- 选择互斥量重试而不是等待旧 PID：避免 PID 复用问题，也直接对应单实例语义。
- 热键、托盘、鼠标 hook 都在互斥量获取之后初始化，因此不会与旧进程冲突。

## 12. 发布流程变更

Updater 依赖以下约定，需要写进 README / CLAUDE.md 的发布清单：

0. 首个带更新器的发布是 `v0.1.2`；`v0.1.1` 已发布资源不动，用户需手动装一次 `v0.1.2`。
1. 修改 `Cargo.toml` 的 `version`，打 tag `vX.Y.Z`。
2. 运行 `build.bat`，得到 `target/release/snowtale-win.exe`。
3. 在 GitHub 创建**正式** Release（非 draft / 非 prerelease），资源命名为
   `SnowTale-Windows-vX.Y.Z-x64.exe`。
4. 确认 GitHub API 为该资源返回 `digest`（新上传的资源会自动计算）。若没有，额外上传
   `SHA256SUMS`，内容为 `<sha256>  SnowTale-Windows-vX.Y.Z-x64.exe`。
5. 发布后不要覆盖或替换资源；建议开启 immutable releases。
6. 发布前按 §14 做本地模拟全流程验证，并对 Release 二进制做一次冒烟测试。

## 13. 体积预算

- 新增运行时 DLL：`winhttp.dll`、`bcrypt.dll`，均为系统自带。
- 预计新增代码 25–70 KiB；`windows` crate 新增 `Win32_Networking_WinHttp` 与
  `Win32_Security_Cryptography` feature 的绑定体积很小。
- 当前 release exe 约 818 KiB；目标 ≤ 1024 KiB。实现后测量；若超预算，优先把
  WinHTTP/BCrypt 改为最小化的手写 `extern "system"` 声明，而不是删功能。

## 14. 测试与验证

单元测试（纯函数，不联网）：

- 版本解析与比较：`v0.1.2`、`0.1.2`、非法 tag、SQL 注入式文件名等。
- JSON fixture：正常响应、字段乱序、缺 `digest`、资源缺失、截断响应。
- 哈希十六进制格式化/比较、资源选择规则。

联调：

- 测试参数只存在于 Debug 构建：`--update-api <url>` 和 `--update-yes` 用
  `#[cfg(debug_assertions)]` 编译，Release 二进制里根本不存在。Release 的检查地址始终是
  硬编码的 GitHub API，因此对话框无需显示可配置地址。
- Debug 构建里 `--update-api` 还额外限制为回环地址（`http://127.0.0.1:<port>`、
  `http://localhost:<port>`），防止误把开发用二进制指向任意服务器。
- 在临时目录放一份 exe 副本运行 Debug 版，配合本地 HTTP 服务（伪造
  `releases/latest` JSON 和 dummy exe），验证：检查 → 确认 → 下载 → 校验 → 替换 →
  重启 → 单实例 → 旧文件清理。`--update-yes` 自动确认，避免人工点对话框。
- **本次 `v0.1.2` 的发布签收标准是本地模拟全流程 + Release 二进制冒烟**：确认 exe 版本号
  （VERSIONINFO 与 `--version` 输出）、托盘、热键、多显示器覆盖和 `snowtale.log` 正常。
- 真实 GitHub 更新链路在 `v0.1.2` 发布后、下一个版本（`v0.1.3`）发布时验证：
  用 `v0.1.2` 升级到 `v0.1.3`，作为首个真实升级用例。`v0.1.2` 本身无法在发布前用真实
  链路自测，因为旧版本没有更新器。
- 失败路径手工验证：断网、错误哈希、只读目录、下载中途退出。

## 15. 涉及文件

- `Cargo.toml`：版本号、`windows` features；不新增运行时依赖。
- `build.rs`、`app.rc`：VERSIONINFO。
- `src/update.rs`（新）：WinHTTP、JSON 提取、SHA-256、下载、替换。
- `src/lib.rs`：导出 `update`。
- `src/main.rs`：参数、检查调度、`WM_APP+2`、`--after-update`、重启。
- `src/tray.rs`：气泡、菜单项、提示文本更新。
- `README.md`、`CLAUDE.md`：用户说明与发布清单。
- `src/update.rs` 内的 `#[cfg(test)]` 单元测试。

## 16. 留给实现者的决定

- WinHTTP/BCrypt 的具体导入方式与 feature 组合。
- 重试次数、超时、下载进度刷新频率的最终数值。
- 是否在统计文本里显示当前版本号。
- 本地测试服务器的具体形态（脚本或 `--update-api` 配套的小工具）。

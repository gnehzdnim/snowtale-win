# SnowTale 自动更新实现计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 为绿色单 exe 的 SnowTale for Windows 增加 GitHub Release 更新检查、SHA-256 校验、一键下载替换和重启，体积保持 1 MiB 以内。

**Architecture:** 新增 `update` 子系统：手写 JSON 解析 + WinHTTP 网络 + CNG SHA-256 + 文件替换。检查/下载/校验全部在后台线程，主线程通过 `WM_APP+2` 接收事件；用户确认后下载，校验通过才替换并重启。

**Tech Stack:** Rust 2021、`windows` 0.101（WinHTTP、BCrypt、Shell）、现有 D3D/D2D 覆盖层、`std::process`/`std::fs`。不新增任何 crate。

**Spec:** `docs/superpowers/specs/2026-12-11-auto-update-design.md`

## Global Constraints

- 首发版本为 **0.1.2**；`v0.1.1` 的 Release 与资源保持原样，不覆盖、不删除。
- 不新增运行时依赖或 crate；网络只用 `winhttp.dll`，哈希只用 `bcrypt.dll`。
- Release exe 必须 ≤ 1 MiB（1,048,576 字节）。
- 只允许从 HTTPS GitHub URL 自动安装；HTTP 只允许回环地址，且只用于 Debug 测试。
- 没有 SHA-256 或大小不符时，绝不自动安装。
- 绝不静默安装：Release 二进制里不存在 `--update-yes` / `--update-api`。
- `--update-api`、`--update-yes` 只编译进 Debug 构建，并限制为回环地址。
- 用户可见文案为中文；代码注释与日志为英文。
- 保留原项目 MIT 署名；不引入原版音乐。
- 平台：Windows 10/11 x64，GNU 工具链。
- **提交规则：计划中的 commit 步骤仅为记录，未经用户明确许可不得执行 `git commit` / `git push`。**

### 构建环境（Git Bash）

```bash
MINGW="$(cygpath -u "$LOCALAPPDATA")/Microsoft/WinGet/Packages/BrechtSanders.WinLibs.POSIX.UCRT_Microsoft.Winget.Source_8wekyb3d8bbwe/mingw64/bin"
export PATH="$MINGW:$HOME/.cargo/bin:$PATH"
```

之后使用 `cargo build` / `cargo test --lib`。如果环境不同，用 `build.bat` 提供 MinGW binutils。

## Review Focus

1. **API 返回非 JSON / 403 限流 / 截断响应**：必须安静失败并写日志，不能崩溃或误判为“已是最新”。
   测试在 Task 5：`rejects_non_json_body`、`rejects_http_error`。
2. **JSON 结构变化、缺 digest、资源名异常**：不能选错资源、不能用缺失哈希继续安装、不能接受带路径分隔符的资源名。
   测试在 Task 2 / Task 5：`parses_reordered_fields`、`digest_missing_is_none`、`selects_exact_asset`、`rejects_asset_name_with_path`。
3. **下载中断、大小不符、哈希不匹配**：删除 `.part`，旧版本保持运行，绝不执行下载文件。
   测试在 Task 3 / Task 4：`verify_file_hash_mismatch`、`download_rejects_size_mismatch`。
4. **安装目录只读、exe 被占用、路径含空格/中文**：给出明确提示，旧版本保持完整，不留下半替换状态。
   测试在 Task 8：`install_at_works_in_path_with_spaces`、`install_at_missing_source_keeps_exe`、`rollback_restores_original`。
5. **重启握手/单实例/热键竞态**：旧进程未退出时新进程必须等待，不能在双实例下丢热键或托盘。
   测试在 Task 8：`acquire_waits_for_release`、`acquire_times_out`，以及 Task 8 的端到端验证。

---

## Task 1: 版本标识与 VERSIONINFO

**Files:**
- Modify: `Cargo.toml`
- Modify: `build.rs`
- Delete: `app.rc`
- Modify: `src/main.rs`

**Interfaces:**
- Produces: `env!("SNOWTALE_VERSION")` 在编译期可用，值为 `CARGO_PKG_VERSION`。
- Produces: `Args.version: bool`，`--version` 打印版本后退出。

- [ ] **Step 1: 修改 Cargo.toml**

将 `version` 从 `0.1.0` 改为 `0.1.2`，并在 `[dependencies.windows].features` 中加入：

```toml
"Win32_Networking_WinHttp",
"Win32_Security_Cryptography",
```

- [ ] **Step 2: 重写 build.rs，生成带版本信息的资源文件**

读取 `CARGO_PKG_VERSION`，生成 `OUT_DIR/snowtale.rc`，包含原图标与 `VERSIONINFO`：

- 图标路径使用绝对路径，正斜杠：`.../assets/app.ico`。
- `FILEVERSION`/`PRODUCTVERSION` 为 `major,minor,patch,0`。
- `StringFileInfo` 的 `040904b0` 块包含 `FileDescription`、`FileVersion`、`ProductName`、`ProductVersion`、`OriginalFilename`。
- 输出 `cargo:rustc-env=SNOWTALE_VERSION=<version>`。
- `cargo:rerun-if-changed=assets/app.ico`，并调用 `embed_resource::compile(&rc_path, embed_resource::NONE)`；失败时 panic。

删除不再使用的 `app.rc`。

- [ ] **Step 3: 增加 `--version`**

在 `Args` 中加入 `version: bool`，解析 `--version`。在 `main()` 解析参数后、单实例检查前：

```rust
if args.version {
    let mut log = log::Log::new();
    log.line(&format!("SnowTale for Windows version {}", env!("SNOWTALE_VERSION")));
    return;
}
```

- [ ] **Step 4: 构建并验证资源版本**

Run: `cargo build --release --bin snowtale-win`
Run:
```powershell
(Get-Item .\target\release\snowtale-win.exe).VersionInfo.ProductVersion
```
Expected: `0.1.2`

Run:
```powershell
Add-Type -AssemblyName System.Drawing; [System.Drawing.Icon]::ExtractAssociatedIcon((Resolve-Path .\target\release\snowtale-win.exe)) -ne $null
```
Expected: `True`（图标仍在）。

- [ ] **Step 5: 验证 `--version`**

Run: `.\target\release\snowtale-win.exe --version`
Run: `Select-String -Path .\target\release\snowtale.log -Pattern 'version=0.1.2'`
Expected: 找到一行包含 `version=0.1.2`。

- [ ] **Step 6: Commit（需用户明确许可）**

```bash
git add Cargo.toml Cargo.lock build.rs app.rc src/main.rs
git commit -m "feat: version identity and Windows version resource"
```

---

## Task 2: 版本比较与 JSON 解析

**Files:**
- Create: `src/update/mod.rs`
- Create: `src/update/json.rs`
- Modify: `src/lib.rs`
- Test: `src/update/mod.rs`, `src/update/json.rs`（`#[cfg(test)]`）

**Interfaces:**
- Produces:
  - `pub const VERSION: &str = env!("SNOWTALE_VERSION");`
  - `pub fn parse_version(s: &str) -> Option<(u64, u64, u64)>`
  - `pub fn is_newer(current: &str, candidate: &str) -> bool`
  - `pub struct ParsedRelease { pub tag: String, pub html_url: String, pub assets: Vec<ParsedAsset> }`
  - `pub struct ParsedAsset { pub name: String, pub url: String, pub size: u64, pub digest: Option<String> }`
  - `pub fn parse_latest_release(json: &str) -> Result<ParsedRelease, String>`
  - `pub fn select_asset<'a>(release: &'a ParsedRelease, tag: &str) -> Option<&'a ParsedAsset>`
  - `pub fn normalize_digest(raw: &str) -> Option<String>`（返回 64 位小写 hex）
  - `pub fn parse_sums(text: &str, asset_name: &str) -> Option<String>`

- [ ] **Step 1: 写失败测试（版本比较）**

在 `src/update/mod.rs` 的 `#[cfg(test)] mod tests` 中：

```rust
#[test]
fn parses_versions_with_optional_v() {
    assert_eq!(parse_version("v0.1.2"), Some((0, 1, 2)));
    assert_eq!(parse_version("0.1.2"), Some((0, 1, 2)));
    assert_eq!(parse_version("v1.20.300"), Some((1, 20, 300)));
}

#[test]
fn rejects_non_numeric_versions() {
    assert_eq!(parse_version("v0.2.0-beta"), None);
    assert_eq!(parse_version("latest"), None);
}

#[test]
fn compares_versions() {
    assert!(is_newer("0.1.2", "v0.1.3"));
    assert!(is_newer("0.1.9", "0.2.0"));
    assert!(!is_newer("0.1.2", "v0.1.2"));
    assert!(!is_newer("0.1.2", "v0.1.1"));
    assert!(!is_newer("0.1.2", "not-a-version"));
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test --lib update::tests::parses_versions_with_optional_v`
Expected: 编译失败（`parse_version` 未定义）。

- [ ] **Step 3: 实现版本函数**

实现 `parse_version`（去掉可选 `v`，只接受恰好三段十进制数字）和 `is_newer`（字典序比较三元组）。

- [ ] **Step 4: 写失败测试（JSON 解析与资源选择）**

在 `src/update/json.rs` 的测试模块中加入一份固定 fixture，覆盖：

```rust
#[test]
fn parses_reordered_fields() { /* 字段顺序打乱，tag/html/assets 仍正确 */ }

#[test]
fn digest_missing_is_none() { /* "digest": null -> None */ }

#[test]
fn normalizes_digest() {
    assert_eq!(normalize_digest("sha256:ABCDEF..."), Some("abcdef...".into()));
    assert_eq!(normalize_digest("md5:..."), None);
}

#[test]
fn selects_exact_asset() { /* 优先 SnowTale-Windows-v0.1.3-x64.exe，其次任一 -x64.exe */ }

#[test]
fn rejects_asset_name_with_path() { /* 资源名含 / 或 \\ 时视为不可用 */ }

#[test]
fn rejects_truncated_json() { /* 不完整对象返回 Err */ }

#[test]
fn parses_sums_line() { /* "<sha>  SnowTale-Windows-v0.1.3-x64.exe" */ }
```

fixture 使用真实 GitHub 字段：`tag_name`、`html_url`、`assets[]`（`name`、`browser_download_url`、`size`、`digest`）。

- [ ] **Step 5: 运行测试确认失败**

Run: `cargo test --lib update::json::tests`
Expected: 编译失败（类型/函数未定义）。

- [ ] **Step 6: 实现 JSON 扫描器**

手写扫描器：定位 `"tag_name"`、`"html_url"`、`"assets": [`；按大括号配对切分顶层资源对象；对每个对象提取 `name`、`browser_download_url`、`size`、`digest`（`null` → `None`）。所有字符串值按最小 JSON 转义处理（`\\\"`、`\\\\`）。资源名包含 `/` 或 `\` 时不参与选择。

在 `src/lib.rs` 加入 `pub mod update;`。

- [ ] **Step 7: 运行测试确认通过**

Run: `cargo test --lib update::`
Expected: 全部 PASS。

- [ ] **Step 8: Commit（需用户明确许可）**

```bash
git add src/update/mod.rs src/update/json.rs src/lib.rs
git commit -m "feat: parse releases and compare versions"
```

---

## Task 3: SHA-256 与文件校验

**Files:**
- Create: `src/update/sha256.rs`
- Modify: `src/update/mod.rs`
- Test: `src/update/sha256.rs`

**Interfaces:**
- Produces:
  - `pub struct Sha256`，`new() -> Result<Self, String>`、`update(&mut self, &[u8]) -> Result<(), String>`、`finish_hex(self) -> Result<String, String>`
  - `pub fn sha256_hex(data: &[u8]) -> Result<String, String>`
  - `pub fn verify_file(path: &Path, expected_size: u64, expected_hex: &str) -> Result<(), String>`

- [ ] **Step 1: 写失败测试（已知向量）**

```rust
#[test]
fn hashes_empty_input() {
    assert_eq!(sha256_hex(b"").unwrap(),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
}

#[test]
fn hashes_abc() {
    assert_eq!(sha256_hex(b"abc").unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
}

#[test]
fn incremental_matches_one_shot() { /* 分三段 update 后 finish，结果一致 */ }
```

- [ ] **Step 2: 运行确认失败**

Run: `cargo test --lib update::sha256::tests`
Expected: 编译失败。

- [ ] **Step 3: 用 CNG 实现**

`BCryptOpenAlgorithmProvider(BCRYPT_SHA256_ALGORITHM)` → `BCryptCreateHash` → `BCryptHashData` → `BCryptFinishHash(32 字节)` → 小写 hex。实现 `Drop` 释放 hash/algorithm handle。

- [ ] **Step 4: 写失败测试（文件校验）**

```rust
#[test]
fn verify_file_accepts_matching() { /* 临时文件写 b"abc"，长度 3，哈希正确 -> Ok */ }

#[test]
fn verify_file_rejects_size() { /* 长度不符 -> Err */ }

#[test]
fn verify_file_hash_mismatch() { /* 哈希不符 -> Err */ }
```

- [ ] **Step 5: 实现 `verify_file` 并跑测试**

Run: `cargo test --lib update::sha256::tests`
Expected: 全部 PASS。

- [ ] **Step 6: Commit（需用户明确许可）**

```bash
git add src/update/sha256.rs src/update/mod.rs
git commit -m "feat: sha256 hashing and file verification"
```

---

## Task 4: WinHTTP 客户端与下载

**Files:**
- Create: `src/update/http.rs`
- Modify: `src/update/mod.rs`
- Test: `src/update/http.rs`

**Interfaces:**
- Produces:
  - `pub fn split_url(url: &str) -> Result<(bool, String, u16, String), String>`（secure, host, port, path）
  - `pub fn http_get(url: &str, headers: &[(&str, &str)], max_bytes: usize) -> Result<Vec<u8>, String>`（仅 200）
  - `pub fn download_to(url: &str, dest: &Path, expected_size: u64, on_progress: &mut dyn FnMut(u64, u64)) -> Result<String, String>`（返回小写 sha256 hex；大小不符或取消时删文件并返回 Err）

- [ ] **Step 1: 写失败测试（URL 切分）**

```rust
#[test]
fn splits_https_url() {
    assert_eq!(split_url("https://api.github.com/repos/x/y").unwrap(),
        (true, "api.github.com".into(), 443, "/repos/x/y".into()));
}

#[test]
fn splits_loopback_http_url() {
    assert_eq!(split_url("http://127.0.0.1:8765/latest.json").unwrap(),
        (false, "127.0.0.1".into(), 8765, "/latest.json".into()));
}

#[test]
fn rejects_unsupported_scheme() { assert!(split_url("ftp://x/y").is_err()); }
```

- [ ] **Step 2: 实现 `split_url` 并跑测试**

Run: `cargo test --lib update::http::tests::splits`
Expected: PASS。

- [ ] **Step 3: 写失败测试（回环 HTTP 服务）**

在 `http.rs` 的测试模块里实现一个最小的 `TcpListener` 服务器：接收一次请求，返回固定响应。测试：

```rust
#[test]
fn http_get_returns_body() { /* 200 + "hello" -> Ok(vec![...]) */ }

#[test]
fn http_get_rejects_non_200() { /* 404 -> Err */ }

#[test]
fn http_get_enforces_max_bytes() { /* 响应大于上限 -> Err */ }

#[test]
fn download_writes_file_and_hashes() { /* 下载后文件内容与返回值哈希正确 */ }

#[test]
fn download_rejects_size_mismatch() { /* expected_size 不符 -> Err 且文件被删除 */ }
```

- [ ] **Step 4: 实现 WinHTTP GET 与流式下载**

- `WinHttpOpen`（`WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY`）、`WinHttpConnect`、`WinHttpOpenRequest`（HTTPS 加 `WINHTTP_FLAG_SECURE`）、`WinHttpSendRequest`、`WinHttpReceiveResponse`、`WinHttpQueryHeaders`（状态码）、`WinHttpReadData`。
- 超时：连接 5s、接收 10s（`WinHttpSetTimeouts`）。
- `http_get` 拒绝非 200，超过 `max_bytes` 立即中止。
- `download_to` 用 `std::fs::File` 流式写入，每块更新 `Sha256` 和进度回调；`expected_size` 不符、读错误或取消时删除 `dest` 并返回 Err。
- 不新增 crate。

- [ ] **Step 5: 运行测试确认通过**

Run: `cargo test --lib update::http::tests`
Expected: 全部 PASS（测试只访问 `127.0.0.1`）。

- [ ] **Step 6: Commit（需用户明确许可）**

```bash
git add src/update/http.rs src/update/mod.rs
git commit -m "feat: WinHTTP client and streaming download"
```

---

## Task 5: 检查更新编排

**Files:**
- Modify: `src/update/mod.rs`
- Test: `src/update/mod.rs`

**Interfaces:**
- Consumes: Task 2 的解析、Task 3 的哈希、Task 4 的 `http_get`。
- Produces:
  - `pub const DEFAULT_API_URL: &str`
  - `pub const RELEASES_PAGE: &str`
  - `pub struct ReleaseInfo { pub version: String, pub tag: String, pub page_url: String, pub asset_name: String, pub asset_url: String, pub size: u64, pub sha256: Option<String> }`
  - `pub fn check_for_update(api_url: &str, current: &str) -> Result<Option<ReleaseInfo>, String>`

- [ ] **Step 1: 写失败测试（用回环服务器）**

复用/复制 Task 4 的测试服务器辅助函数，覆盖：

```rust
#[test]
fn newer_release_with_digest_is_available() { /* v0.1.3 + sha256 -> Some */ }

#[test]
fn same_version_is_up_to_date() { /* v0.1.2 -> None */ }

#[test]
fn digest_missing_is_allowed_but_has_no_hash() {
    /* Some(ReleaseInfo { sha256: None, .. })；主程序据此禁用自动安装 */
}

#[test]
fn sums_asset_supplies_hash() {
    /* digest 缺失时，同一 release 的 SHA256SUMS 提供哈希 */
}

#[test]
fn rejects_non_json_body() { /* HTML/空 body -> Err */ }

#[test]
fn rejects_http_error() { /* 403 -> Err */ }

#[test]
fn rejects_plain_http_asset_from_https_api() {
    /* asset URL 为 http://example.com -> Err；https 或回环 http 才允许 */
}
```

- [ ] **Step 2: 实现 `check_for_update`**

1. `http_get(api_url, GitHub headers, 256 * 1024)`。
2. `parse_latest_release`，`parse_version(tag)`；不支持的 tag 返回 `Ok(None)`。
3. `!is_newer(current, tag)` → `Ok(None)`。
4. `select_asset`；无资源 → `Err`。
5. 哈希：`normalize_digest(asset.digest)`；否则若存在 `SHA256SUMS` 资源，取回（上限 64 KiB）并 `parse_sums`；否则 `None`。
6. 资源 URL 必须是 HTTPS，或是回环 `http://127.0.0.1` / `http://localhost`；否则 `Err`。
7. `size` 必须在 `(0, 8 MiB]`。
8. 返回 `ReleaseInfo`。

- [ ] **Step 3: 运行测试确认通过**

Run: `cargo test --lib update::tests`
Expected: 全部 PASS。

- [ ] **Step 4: Commit（需用户明确许可）**

```bash
git add src/update/mod.rs
git commit -m "feat: check GitHub releases for updates"
```

---

## Task 6: 本地更新测试服务器

**Files:**
- Create: `src/bin/update_server.rs`

**Interfaces:**
- Produces: `update_server <dir> <port>`，在 `127.0.0.1:<port>` 上提供 `<dir>` 下的文件；`.json` → `application/json`，其他 → `application/octet-stream`；未知文件 404。

- [ ] **Step 1: 实现最小 HTTP/1.1 静态服务器**

使用 `std::net::TcpListener`、`std::io::{Read, Write}`、每个连接一个线程。只处理 GET；返回 `Content-Length`、`Connection: close`。打印监听地址。

- [ ] **Step 2: 验证**

Run: `cargo run --bin update_server -- . 8765`
在另一个终端：
```bash
curl -i http://127.0.0.1:8765/Cargo.toml
```
Expected: `HTTP/1.1 200 OK` 且返回 Cargo.toml 内容；请求不存在的文件返回 404。

- [ ] **Step 3: Commit（需用户明确许可）**

```bash
git add src/bin/update_server.rs
git commit -m "test: local update server for end-to-end checks"
```

---

## Task 7: 主程序集成（检查、托盘、下载）

**Files:**
- Modify: `src/update/mod.rs`
- Modify: `src/main.rs`
- Modify: `src/tray.rs`

**Interfaces:**
- Consumes: Task 5 的 `check_for_update` / `ReleaseInfo`，Task 4 的 `download_to`。
- Produces（`update` 模块）:
  - `pub const WM_UPDATE_EVENT: u32 = WM_APP + 2;`
  - `pub enum UpdateEvent { Available(ReleaseInfo), UpToDate, Failed(String), Downloaded(ReleaseInfo, PathBuf) }`
  - `pub fn start_check(hwnd: HWND, api_url: String)`
  - `pub fn start_download(hwnd: HWND, info: ReleaseInfo)`
  - `pub fn take_event() -> Option<UpdateEvent>`
  - `pub fn progress_percent() -> Option<u32>`
  - `pub fn is_busy() -> bool`
  - `pub fn cancel()`
  - `pub fn updates_dir() -> PathBuf`
- Produces（`tray`）:
  - `pub fn set_tip(&self, text: &str)`
  - `pub fn show_balloon(&self, title: &str, text: &str)`

- [ ] **Step 1: 实现检查线程与事件**

静态量：`EVENT: Mutex<Option<UpdateEvent>>`、`PROGRESS: AtomicU32`（`u32::MAX` 表示未知）、`BUSY: AtomicBool`、`CANCEL: AtomicBool`。

`start_check`：`BUSY.swap(true)` 失败则忽略；线程内 `check_for_update`，写事件，`BUSY=false`，`PostMessageW(hwnd, WM_UPDATE_EVENT, 0, 0)`。实现 `take_event`、`is_busy`、`cancel`。

- [ ] **Step 2: 实现下载线程**

`start_download`：同样 busy 保护；`create_dir_all(updates_dir())`；目标文件名只取 `asset_name` 的文件名部分；下载到 `<name>.part`，验证大小/哈希后改名为最终路径；失败删除 `.part`；事件 `Downloaded` 或 `Failed`。进度用 `PROGRESS.store(downloaded * 100 / total)`；取消时线程在块间检查 `CANCEL`。实现 `progress_percent`。

- [ ] **Step 3: 扩展托盘**

`Tray::set_tip` 与 `show_balloon` 都构造 `NOTIFYICONDATAW`（`cbSize`、`hWnd`、`uID = 1`），分别用 `NIF_TIP` / `NIF_INFO` 调 `NIM_MODIFY`。气泡标题/正文用 UTF-16 截断到字段长度。

- [ ] **Step 4: 扩展 `Args` 与 `App`**

`Args` 新增：
```rust
no_update: bool,           // --no-update
after_update: bool,        // --after-update
#[cfg(debug_assertions)] update_api: Option<String>, // --update-api <url>
#[cfg(debug_assertions)] update_yes: bool,           // --update-yes
```

`App` 新增：
```rust
update_available: Option<update::ReleaseInfo>,
update_manual: bool,
update_busy: bool,
next_update_check: Option<Instant>,
after_update: bool,
update_auto_yes: bool,
update_api: Option<String>,
original_args: Vec<std::ffi::OsString>,
```

`original_args` 保存 `std::env::args_os().skip(1)`，供重启时复用。

- [ ] **Step 5: 调度与消息处理**

- 自动检查：仅 Release、非 `--no-update`、非 `--after-update`、非 `--seconds`；启动后 5 秒首次，之后每 24 小时。
- Debug 下 `--update-api` 强制启动即检查一次（即使有 `--seconds`）。
- 托盘菜单新增“检查更新”（id 3）；有可用更新且不忙时新增“下载并安装更新 vX.Y.Z”（id 4）。
- 托盘回调新增 `NIN_BALLOONUSERCLICK`：有可用更新时弹出确认框。
- `WM_UPDATE_EVENT` → `with_app(|app| app.on_update_event())`。
- `Available`：
  - `update_yes`（Debug）→ 直接 `start_download`；
  - 手动检查 → 弹确认框；
  - 自动检查 → 托盘气泡 + 菜单项。
- `UpToDate`：手动检查才弹“已是最新版本 vX.Y.Z”。
- `Failed`：写日志；手动检查才弹错误。
- `Downloaded`：本任务只记录日志并显示“下载完成”；Task 8 接入安装。
- 确认框文案（中文）说明来源、未签名、会重启；是=下载，否=打开发布页，取消=稍后。`sha256.is_none()` 时只提示“未提供校验值，无法自动安装”并打开发布页。
- 每帧读取 `progress_percent()`，变化时 `tray.set_tip("正在下载更新 N%…")`，限频约 1 秒。

- [ ] **Step 6: 端到端验证（只到下载完成）**

1. 构建 Debug：`cargo build --bin snowtale-win`。
2. 准备目录：
   - `tmp/update-e2e/asset.exe` = 复制 `target/debug/snowtale-win.exe`；
   - 用 PowerShell `Get-FileHash` 和文件长度生成 `tmp/update-e2e/latest.json`：
     `tag_name: "v0.1.3"`、`html_url`、`assets[0]` 的 `name`、`browser_download_url: "http://127.0.0.1:8765/asset.exe"`、`size`、`digest: "sha256:<hash>"`。
3. 启动服务器：`cargo run --bin update_server -- tmp/update-e2e 8765`。
4. 复制 Debug exe 到 `tmp/install/snowtale-win.exe`，运行：
   `.\tmp\install\snowtale-win.exe --update-api http://127.0.0.1:8765/latest.json --update-yes --seconds 15`。
5. 检查：
   - `tmp/install/snowtale.log` 包含 `update available` 和 `download complete`；
   - `%LOCALAPPDATA%\SnowTale\updates\asset.exe` 存在，`Get-FileHash` 与 fixture 一致；
   - 没有安装/替换发生（本任务尚未实现）。

- [ ] **Step 7: Commit（需用户明确许可）**

```bash
git add src/update/mod.rs src/main.rs src/tray.rs
git commit -m "feat: update checks, tray prompts, background download"
```

---

## Task 8: 安装、重启与回滚

**Files:**
- Create: `src/update/install.rs`
- Create: `src/single_instance.rs`
- Modify: `src/update/mod.rs`
- Modify: `src/lib.rs`
- Modify: `src/main.rs`
- Test: `src/update/install.rs`, `src/single_instance.rs`

**Interfaces:**
- Produces（install）:
  - `pub struct InstallTarget { pub exe_path: PathBuf, pub new_path: PathBuf, pub old_path: PathBuf }`
  - `pub fn install_at(exe_path: &Path, verified: &Path) -> Result<InstallTarget, String>`
  - `pub fn install(verified: &Path) -> Result<InstallTarget, String>`（使用 `current_exe`）
  - `pub fn rollback(target: &InstallTarget) -> Result<(), String>`
  - `pub fn spawn_new(target: &InstallTarget, args: &[OsString]) -> Result<(), String>`
  - `pub fn cleanup_old_current()`
  - `pub fn cleanup_stale(dir: &Path)`
- Produces（single_instance）:
  - `pub const APP_MUTEX: &str = "Local\\SnowTaleWin.SingleInstance";`
  - `pub fn acquire(name: &str, wait: Duration) -> Option<HANDLE>`（拿不到返回 `None`；成功返回句柄，调用方需保持其存活到进程结束，测试里可 `CloseHandle` 释放）

- [ ] **Step 1: 写失败测试（安装/回滚）**

在 `src/update/install.rs` 测试模块中：

```rust
#[test]
fn install_at_replaces_and_keeps_old() {
    // temp dir; 写 exe=old, verified=new
    // install_at -> exe 内容为 new, .old 内容为 old
}

#[test]
fn install_at_works_in_path_with_spaces() {
    // 目录名包含空格和中文
}

#[test]
fn install_at_missing_source_keeps_exe() {
    // verified 不存在 -> Err，原 exe 内容不变
}

#[test]
fn rollback_restores_original() {
    // install_at 成功后 rollback -> exe 内容恢复为 old
}
```

- [ ] **Step 2: 实现 `install_at` / `rollback` / 清理**

`new_path` / `old_path` 通过在文件名后追加 `.new` / `.old` 得到（用 `OsString`，不要用 `with_extension`，避免破坏名字）。

步骤：复制 verified → `.new`；重试 10 次 × 50 ms 把 exe → `.old`；把 `.new` → exe；失败时把 `.old` 改回并返回 Err。`rollback` 删除当前 exe、把 `.old` 改回原名。`cleanup_stale` 删除目录中修改时间超过 7 天且以 `.part` / `.new` 结尾的文件。

- [ ] **Step 3: 写失败测试（单实例等待）**

在 `src/single_instance.rs`：

```rust
#[test]
fn acquire_waits_for_release() {
    // 线程 A acquire 唯一名字 -> Some(handle)，持有 500ms 后 CloseHandle
    // 主线程 acquire(name, 2s) 返回 Some，耗时 >= 400ms；测试结束 CloseHandle
}

#[test]
fn acquire_times_out() {
    // 线程 A 持有 1s；主线程 acquire(name, 100ms) 返回 None
    // 线程 A 释放后，主线程再次 acquire 返回 Some
}
```

- [ ] **Step 4: 实现单实例并替换 main 中的旧逻辑**

`acquire` 循环 `CreateMutexW`：`ERROR_ALREADY_EXISTS` 时关闭句柄并 sleep 100ms 重试，直到超时；成功则把句柄返回给调用方。

`main()` 中：

```rust
let wait = if args.after_update { Duration::from_secs(15) } else { Duration::ZERO };
let Some(_instance) = single_instance::acquire(single_instance::APP_MUTEX, wait) else {
    if args.after_update {
        // MessageBox: 旧版仍在运行，新版本已就位，将在下次启动时生效
    }
    return;
};
// `_instance` 必须存活到 main 结束，不能提前 drop。
```

删除原来内联的 mutex 代码。

- [ ] **Step 5: 接入安装与重启**

`App::on_update_event` 的 `Downloaded(info, path)`：

1. `let target = install::install(&path)`。
   - `Err`：`install_at` 已经自行恢复旧 exe（或返回了需要手工处理的路径）；弹框说明原因并给出下载路径/“打开发布页”；继续运行当前版本，结束。
2. `install::spawn_new(&target, &filtered_args)`。
   - `filtered_args` 去掉 `--after-update`、`--update-api` 及其值、`--update-yes`、`--no-update`。
   - `Ok`：设置 `restart_after_update = true`，`PostQuitMessage(0)`。
   - `Err`：调用 `install::rollback(&target)`。回滚成功则弹框“启动新版本失败，已回滚”；回滚失败则给出两个文件的完整路径和手工恢复步骤。

- [ ] **Step 6: 处理 `--after-update` 与清理**

- `App::new` 跳过自动检查。
- 启动时 `cleanup_stale(&updates_dir())`。
- 运行满 10 秒后 `cleanup_old_current()` 并写日志（只尝试一次）。

- [ ] **Step 7: 跑单元测试**

Run: `cargo test --lib update::install::tests`
Run: `cargo test --lib single_instance::tests`
Expected: 全部 PASS。

- [ ] **Step 8: 端到端验证（真实替换与重启）**

1. 构建 Debug：`cargo build --bin snowtale-win`。
2. `tmp/install/snowtale-win.exe` = 旧副本。
3. `tmp/update-e2e/asset.exe` = 旧副本追加 64 KiB 字节（仍是可执行 PE），这样哈希不同但可运行。
4. 生成 `latest.json`（v0.1.3、`asset.exe` 的 size/digest/url）。
5. 启动 `update_server`。
6. 运行：`.\tmp\install\snowtale-win.exe --update-api http://127.0.0.1:8765/latest.json --update-yes --seconds 20`。
7. 验证：
   - 旧进程退出，新进程启动；
   - `tmp/install/snowtale-win.exe` 的哈希等于 `asset.exe`；
   - 出现过 `snowtale-win.exe.old`，10 秒后被删除；
   - `snowtale.log` 有两次启动记录；新进程没有注册热键失败、没有双实例错误；
   - 新进程日志包含 `after-update` 相关行。

- [ ] **Step 9: Commit（需用户明确许可）**

```bash
git add src/update/install.rs src/single_instance.rs src/update/mod.rs src/lib.rs src/main.rs
git commit -m "feat: self-replace, restart handshake, and rollback"
```

---

## Task 9: 文档、发布清单与最终验证

**Files:**
- Modify: `README.md`
- Modify: `CLAUDE.md`

- [ ] **Step 1: 更新 README**

增加“自动更新”一节：

- Release 构建启动 5 秒后检查，之后每 24 小时一次；托盘“检查更新”可手动触发。
- 首次带更新器的是 v0.1.2；v0.1.1 用户需手动安装一次。
- 只从 GitHub Releases 下载，校验 SHA-256，需用户确认；构建未签名。
- `--no-update` 关闭联网检查。

- [ ] **Step 2: 更新 CLAUDE.md**

- 模块表加入 `src/update/`、`src/single_instance.rs`、`src/bin/update_server.rs`。
- 命令：`cargo test --lib`、`cargo run --bin update_server -- <dir> <port>`。
- 发布清单：版本号 = tag = `vX.Y.Z`；正式 Release；资源名 `SnowTale-Windows-vX.Y.Z-x64.exe`；不要覆盖已发布资源；建议 2FA + immutable releases。
- 体积预算与无代码签名的安全说明。

- [ ] **Step 3: 最终验证**

Run: `cargo test --lib`
Expected: 全部 PASS。

Run: `cargo build --release --bin snowtale-win`
Run:
```powershell
(Get-Item .\target\release\snowtale-win.exe).Length
```
Expected: ≤ 1048576。

Run: `.\target\release\snowtale-win.exe --seconds 20`
检查 `target\release\snowtale.log`：有 `ready:`、`fps=` 行，无 `draw error`、无连续 `present hr=`。

- [ ] **Step 4: Commit（需用户明确许可）**

```bash
git add README.md CLAUDE.md
git commit -m "docs: update behavior, release checklist, and test workflow"
```

---

## 自查记录

- **Spec 覆盖**：版本标识（Task 1）、检查（Task 5/7）、下载校验（Task 3/4）、替换重启（Task 8）、托盘/确认（Task 7）、发布流程（Task 9）、体积（Task 9）、测试（Task 2–8）。
- **Review Focus 测试**：已分别落在 Task 2/3/4/5/8。
- **类型一致性**：`ReleaseInfo` 在 Task 5 定义，Task 7/8 只消费；`InstallTarget` 在 Task 8 定义并使用；`UpdateEvent` 在 Task 7 定义，Task 8 扩展消费。
- **提交**：所有 commit 步骤都受用户许可约束。

# 连接管理与任务配置绑定实施计划

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 为 LLS 实现 MuMu ADB 与阴阳师桌面端专版的自动发现、候选选择、配置独占绑定和多配置并行运行。

**Architecture:** 连接发现器分别枚举 MuMu ADB 设备和桌面端游戏窗口，统一连接管理器负责候选、绑定和失效释放。任务配置持久化自身任务参数和目标绑定，运行时为每个配置维护独立 worker、事件通道和停止控制。

**Tech Stack:** Rust 2021、eframe/egui 0.29.1、serde/serde_json、Windows API（windows-sys）、本机 ADB 命令行。

**Spec:** `docs/superpowers/specs/2026-12-23-connection-management-design.md`

## Global Constraints

- 自动发现本机可用的 MuMu ADB 设备和已打开的阴阳师桌面端专版窗口。
- 用户从候选列表中选择绑定，不填写 ADB 端口、设备序列号、PID 或 HWND。
- 每个任务配置至多绑定一个目标，同一个目标至多属于一个配置。
- 多个配置可以同时运行，各自维护任务、日志、状态和停止操作。
- 目标离线或窗口关闭后自动解除绑定，目标重新出现后需要重新选择绑定。
- MuMu ADB 与桌面窗口按各自类型发现，不进行跨类型候选合并。
- 桌面候选按标题“阴阳师-MuMu模拟器专版”筛选，并用 PID 和 HWND 区分实例。
- 本计划接入连接和多配置运行框架，任务执行仍调用当前安全占位实现，不加入游戏输入和图像识别逻辑。

---

## 文件结构

- `src/profiles.rs` 定义任务配置和 JSON 持久化，隔离配置存储与 UI。
- `src/connections/mod.rs` 定义目标标识并导出连接领域类型和发现器接口。
- `src/connections/discovery.rs` 合并两类发现结果并统一错误类型。
- `src/connections/mumu.rs` 发现 MuMu 配置中的 ADB 端点并核实设备在线状态。
- `src/connections/desktop.rs` 枚举、筛选桌面端窗口并生成预览。
- `src/connections/manager.rs` 管理候选刷新、绑定唯一性及目标失效后的解绑。
- `src/runtime.rs` 从单任务状态改为按配置 ID 管理独立运行实例。
- `src/app.rs` 初始化配置、连接管理器和运行时，并轮询各配置事件。
- `src/ui/tasks.rs` 展示配置选择、任务参数和启动状态。
- `src/ui/connections.rs` 展示候选目标、窗口预览、占用状态和绑定操作。
- `src/main.rs` 声明新增模块。
- `Cargo.toml` 增加序列化和 Windows API 依赖。

## Task 1: 配置模型与持久化

**Files:**
- Modify: `Cargo.toml`
- Create: `src/profiles.rs`
- Modify: `src/connections/mod.rs`
- Modify: `src/main.rs`

**Interfaces:**
- `TargetId::AdbSerial(String)` identifies one ADB device.
- `TargetId::DesktopWindow { pid: u32, hwnd: isize }` identifies one current Windows window instance.
- `TaskProfile { id: u64, name: String, task_id: String, repeat_count: u32, target: Option<TargetId> }`
- `ProfileStore::load(path: impl AsRef<Path>) -> Result<Self, ProfileError>`
- `ProfileStore::open_default() -> Result<Self, ProfileError>`
- `ProfileStore::save_default(&self) -> Result<(), ProfileError>`
- `ProfileStore::save(&self, path: impl AsRef<Path>) -> Result<(), ProfileError>`
- `ProfileStore::profiles(&self) -> &[TaskProfile]`
- `ProfileStore::get_mut(&mut self, id: u64) -> Option<&mut TaskProfile>`
- `ProfileStore::create(&mut self, name: String, task_id: String, repeat_count: u32) -> u64`
- `ProfileStore::rename(&mut self, id: u64, name: String) -> Result<(), ProfileError>`
- `ProfileStore::remove(&mut self, id: u64) -> bool`
- `TargetId` is declared in `src/connections/mod.rs` in this task so profile persistence can serialize an optional target.

- [ ] **Step 1: Add serde dependencies and test profile JSON round-tripping**

Add `serde` with `derive` and `serde_json` to `Cargo.toml`. Define serializable `TargetId` in `src/connections/mod.rs`, then define a profile fixture and test save/load using a unique file in the system temporary directory. Assert ID, name, task ID, repeat count, and target survive the round trip.

```rust
fn unique_temp_path(label: &str) -> std::path::PathBuf {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("lls-{label}-{}-{nonce}.json", std::process::id()))
}

#[test]
fn profile_store_round_trips_profiles() {
    let path = unique_temp_path("profiles-round-trip");
    let mut store = ProfileStore::default();
    let id = store.create("御魂日常".into(), "soul_run".into(), 10);
    store.profiles[0].target = Some(TargetId::AdbSerial("127.0.0.1:16384".into()));
    store.save(&path).unwrap();

    let loaded = ProfileStore::load(&path).unwrap();
    assert_eq!(loaded.profiles()[0].name, "御魂日常");
    assert_eq!(loaded.profiles()[0].task_id, "soul_run");
    assert_eq!(loaded.profiles()[0].repeat_count, 10);
    assert_eq!(loaded.profiles()[0].id, id);
    assert_eq!(loaded.profiles()[0].target, Some(TargetId::AdbSerial("127.0.0.1:16384".into())));
    std::fs::remove_file(path).unwrap();
}
```

- [ ] **Step 2: Run the new profile test and verify it fails before implementation**

Run `cargo test profiles::tests::profile_store_round_trips_profiles -- --exact`. Expected result is a compile failure because the profile store is not implemented.

- [ ] **Step 3: Implement the profile model and atomic JSON save**

Implement the interfaces above. `open_default` stores profiles under `%APPDATA%/LLS/profiles.json` on Windows and under `$XDG_CONFIG_HOME/LLS/profiles.json` or `$HOME/.config/LLS/profiles.json` elsewhere. Tests pass an explicit temporary path. Save to a sibling temporary file, then replace the destination so a partial write does not truncate the last valid profile file. `create` assigns a monotonically increasing ID from a persisted `next_id`, starting at 1. `rename` changes only the requested profile name. `remove` removes only the requested profile.

- [ ] **Step 4: Test profile IDs, removal, and malformed data handling**

Add tests proving IDs increase after deletion and malformed JSON returns `ProfileError` without panicking.

```rust
let first = store.create("配置 A".into(), "soul_run".into(), 10);
assert!(store.remove(first));
let second = store.create("配置 B".into(), "soul_run".into(), 10);
assert!(second > first);
```

Run `cargo test profiles::tests` and expect all profile tests to pass.

- [ ] **Step 5: Commit the profile persistence unit**

Run `git add Cargo.toml Cargo.lock src/main.rs src/profiles.rs src/connections/mod.rs` and commit with `feat: add persistent task profiles`.

## Task 2: Connection targets and automatic discovery

**Files:**
- Modify: `src/connections/mod.rs`
- Create: `src/connections/discovery.rs`
- Create: `src/connections/mumu.rs`
- Create: `src/connections/desktop.rs`
- Modify: `Cargo.toml`
- Modify: `src/main.rs`

**Interfaces:**
- `TargetKind::{MumuAdb, DesktopWindow}` distinguishes discovery paths.
- `TargetCandidate { id: TargetId, kind: TargetKind, title: String, detail: String, preview: Option<PreviewImage> }` is a display-ready candidate.
- `PreviewImage { width: usize, height: usize, rgba: Vec<u8> }` carries pixels without an egui dependency.
- `TargetDiscovery: Send + Sync` exposes `kind(&self) -> TargetKind` and `discover(&self) -> Result<Vec<TargetCandidate>, DiscoveryError>` for one backend.
- `TargetConnector::kind(&self) -> TargetKind` and `TargetConnector::connect(&self, id: &TargetId) -> Result<Box<dyn TargetSession>, ConnectionError>` identify a backend and open one selected target.
- `TargetSession: Send` exposes `check_available(&self) -> Result<(), ConnectionError>` to verify that the target remains connected.
- `DiscoveryReport { candidates: Vec<TargetCandidate>, errors: Vec<DiscoveryError>, successful_kinds: HashSet<TargetKind> }` retains successful backend results and per-backend errors.
- `discover_all(&[Arc<dyn TargetDiscovery>]) -> DiscoveryReport` retains per-backend errors while returning successful backend results.

- [ ] **Step 1: Add session and candidate types and test target identity**

Complete `TargetSession`, `TargetKind`, `TargetCandidate`, and `PreviewImage` in `src/connections/mod.rs`. `TargetId` comes from Task 1. Add tests that two windows with different handles remain distinct and that candidates preserve their target kind.

- [ ] **Step 2: Implement MuMu ADB discovery from local MuMu instance data**

In `src/connections/mumu.rs`, follow the OAS MuMu configuration discovery approach to find local instance ADB endpoints, locate the available ADB executable from the MuMu installation or `PATH`, issue `adb connect <endpoint>`, and query `adb devices`. Bound each ADB process to three seconds and kill it on timeout. Treat an endpoint absent from a successful `adb devices` result as offline. Return only online devices whose serial maps to a discovered MuMu endpoint. Implement `TargetConnector` for MuMu by using the selected serial for a bounded `adb -s <serial> get-state` check. Keep ports and serials in `TargetId` only. Separate parsing from process execution so configuration parsing has fixture-based unit tests and ADB output parsing has tests for `device`, `offline`, and `unauthorized` rows.

```rust
#[test]
fn adb_device_parser_keeps_only_online_rows() {
    let output = "List of devices attached\n127.0.0.1:16384\tdevice\n127.0.0.1:16385\toffline\n127.0.0.1:16386\tunauthorized\n";
    assert_eq!(parse_online_serials(output), vec!["127.0.0.1:16384".to_owned()]);
}
```

- [ ] **Step 3: Implement desktop window discovery and preview**

Add the required `windows-sys` features for window enumeration, text, PID, visibility, GDI capture, and window validity checks. Enumerate visible top-level windows, read title/PID/HWND, and retain windows matching `阴阳师-MuMu模拟器专版`. Use PID and HWND together for identity. Implement `TargetConnector` for desktop windows by verifying HWND validity and that its current PID still matches. Capture a bounded preview with `PrintWindow` and convert it to RGBA bytes. Unit-test title filtering and candidate identity using pure helper functions. Keep Win32 enumeration behind `#[cfg(target_os = "windows")]`; on other platforms return a clear unsupported-platform discovery error.

```rust
#[test]
fn desktop_filter_accepts_only_special_edition_title() {
    assert!(is_target_title("阴阳师-MuMu模拟器专版"));
    assert!(!is_target_title("阴阳师-网易游戏"));
}
```

- [ ] **Step 4: Combine discovery results without hiding backend failures**

Implement `discover_all` so one backend failure does not discard successful candidates from the other. Populate `successful_kinds` only for backends whose enumeration completed, including successful empty results. Add tests for ADB success plus desktop failure, both successful, and empty success results. Run `cargo test connections::` and expect all pure discovery tests to pass.

- [ ] **Step 5: Commit discovery and connector backends**

Run `git add Cargo.toml Cargo.lock src/main.rs src/connections` and commit with `feat: discover MuMu and desktop game targets`.

## Task 3: Exclusive bindings and target-loss release

**Files:**
- Create: `src/connections/manager.rs`
- Modify: `src/connections/mod.rs`
- Modify: `src/profiles.rs`

**Interfaces:**
- `BindingError::{ProfileNotFound, CandidateNotFound, TargetAlreadyBound { profile_id: u64 }}` describes rejected binding operations.
- `ConnectionManager::new(connectors: Vec<Box<dyn TargetConnector>>) -> Self`
- `ConnectionManager::refresh(&mut self, store: &mut ProfileStore, report: DiscoveryReport) -> RefreshSummary`
- `ConnectionManager::bind(&self, store: &mut ProfileStore, profile_id: u64, target_id: &TargetId) -> Result<(), BindingError>`
- `ConnectionManager::unbind(&self, store: &mut ProfileStore, profile_id: u64) -> Result<(), BindingError>`
- `ConnectionManager::candidate(&self, target_id: &TargetId) -> Option<&TargetCandidate>`
- `ConnectionManager::connect(&self, target_id: &TargetId) -> Result<Box<dyn TargetSession>, ConnectionError>`
- `ConnectionManager::bound_target(&self, profile_id: u64) -> Option<&TargetId>`
- `RefreshSummary { candidates: Vec<TargetCandidate>, released: Vec<(u64, TargetId)>, errors: Vec<DiscoveryError> }`
- `refresh` compares candidates only for kinds in `DiscoveryReport::successful_kinds`, so a failed backend query does not falsely clear its bindings. A successfully enumerated but absent target is offline and is released.

- [ ] **Step 1: Write tests for unique ownership and valid binding**

Test binding target A to profile 1, rejecting a second bind of target A to profile 2, allowing target B for profile 2, and rejecting an unknown profile or candidate. Use in-memory `ProfileStore` values and synthetic `TargetCandidate` values.

```rust
manager.bind(&mut store, first_profile, &target_a).unwrap();
assert!(matches!(
    manager.bind(&mut store, second_profile, &target_a),
    Err(BindingError::TargetAlreadyBound { .. })
));
manager.bind(&mut store, second_profile, &target_b).unwrap();
```

- [ ] **Step 2: Implement binding and unbinding invariants**

Implement `bind` to require an existing profile and currently discovered candidate. Before mutation, reject any target already assigned to another profile. Implement `unbind` to clear only the requested profile's target. Leave persistence to the app action handler so manager tests can use in-memory profiles.

- [ ] **Step 3: Write target-loss and refresh tests**

Test that an absent previously bound target is removed from its profile and appears in `RefreshSummary::released`. Test that a target reported by one successful backend remains available when the other backend reports an error. Test that reopening a desktop window with a new HWND creates a new unbound candidate.

- [ ] **Step 4: Implement refresh and automatic release**

Replace the current candidate snapshot for each successfully enumerated backend. For each target identity absent from the successful discovery snapshot of its own kind, clear matching profile bindings and report the release. A target whose backend returned an error remains bound because availability was not determined. Keep errors visible in `RefreshSummary` so the UI can report unavailable discovery. Leave persistence to the app action handler after processing the full refresh.

- [ ] **Step 5: Run binding tests and commit the manager**

Run `cargo test connections::manager` and expect exclusive binding, reassignment, and loss-release cases to pass. Commit with `feat: enforce exclusive target bindings`.

## Task 4: Profile and candidate selection UI

**Files:**
- Create: `src/ui/connections.rs`
- Modify: `src/ui/mod.rs`
- Modify: `src/ui/tasks.rs`
- Modify: `src/app.rs`

**Interfaces:**
- `connections::show(ui: &mut egui::Ui, candidates: &[TargetCandidate], profiles: &[TaskProfile], selected_profile_id: u64) -> ConnectionAction`
- `ConnectionAction::{None, Refresh, Bind { profile_id, target_id }, Unbind { profile_id }, CreateProfile, RenameProfile { profile_id, name }, DeleteProfile(u64)}`
- `LlsApp` owns `ProfileStore`, `ConnectionManager`, and the selected profile ID. The connection view emits actions, and `LlsApp` applies them through the manager and profile store.

- [ ] **Step 1: Add profile selector and lifecycle controls**

Update task pages to select among profiles and expose create, rename, and delete actions. On first launch, create a starter profile named `配置 1` with task `soul_run` and repeat count 10 if the persisted store is empty. New profiles start with the currently selected task and repeat count. Deleting a profile is disabled while that profile has an active run.

- [ ] **Step 2: Build the candidate list and binding display**

In `src/ui/connections.rs`, show a refresh action and candidate cards with target type, title, detail, optional desktop preview, and binding owner. Disable candidates bound to another profile. Show the selected profile's current binding and provide an unbind action. Keep serial, PID, HWND, and port out of editable controls.

- [ ] **Step 3: Route UI actions through the connection manager**

Apply bind/unbind/refresh/profile actions in `LlsApp`, persist successful changes with `ProfileStore::save_default`, and show discovery or binding errors in the existing status/log surfaces. On profile deletion, call manager unbind before removing the profile. Keep discovery backends in an `Arc<dyn TargetDiscovery>` list owned by `LlsApp`. Run `discover_all` in a background worker on app startup, on explicit refresh, and every two seconds while the app is open. Allow one discovery request at a time, and apply reports on the UI thread so candidate and profile state remains serialized.

- [ ] **Step 4: Run UI-facing and build checks**

Run `cargo test` and `cargo check`. Verify the candidate action returns `ConnectionAction::Bind` for an unoccupied target and does not return a bind action for a target owned by another profile. Verify backend errors appear in the UI status and a missing desktop preview still leaves its candidate selectable.

- [ ] **Step 5: Commit the configuration UI**

Run `git add src/app.rs src/profiles.rs src/ui` and commit with `feat: add profile target binding UI`.

## Task 5: Independent runtime per profile

**Files:**
- Modify: `src/runtime.rs`
- Modify: `src/app.rs`
- Modify: `src/ui/tasks.rs`
- Modify: `src/connections/manager.rs`

**Interfaces:**
- `RunEvent { profile_id: u64, kind: RunEventKind }`
- `RunEventKind::{Status(String), Finished(String), Failed(String)}`
- `RunRegistry::start(profile: TaskProfile, session: Box<dyn TargetSession>) -> Result<(), StartError>`
- `RunRegistry::stop(profile_id: u64) -> Result<(), StopError>`
- `RunRegistry::target_lost(profile_id: u64, reason: String)` cancels only the affected worker and records a failed run event.
- `RunRegistry::poll() -> Vec<RunEvent>`
- `RunRegistry::is_running(profile_id: u64) -> bool`

- [ ] **Step 1: Add runtime registry tests using a fake target session**

Test that two different profile IDs can run concurrently, a duplicate start for one profile is rejected, stopping profile 1 does not stop profile 2, and a disconnected target produces a failed event only for its profile. Use a fake `TargetSession` so tests do not require a live emulator or window.

- [ ] **Step 2: Implement per-profile worker and cancellation state**

Replace the single `start_task` channel path with `RunRegistry`. Store one worker handle, cancellation sender, and event receiver per active profile. Use `std::sync::mpsc` and one worker thread per active profile. Check `TargetSession::check_available` before starting the existing safe task placeholder. Emit `Finished` on normal exit, `Failed` on target loss or executor error, and remove completed workers during polling.

- [ ] **Step 3: Gate start on current profile binding**

Update start handling to obtain the selected profile's current target from `ConnectionManager`, connect it through the appropriate `TargetConnector`, and pass the resulting session to `RunRegistry`. Reject start with a readable message when no binding exists, the binding was released, or connection verification fails. Preserve task ID and repeat count from the profile.

- [ ] **Step 4: Reflect independent state, logs, and stop actions in the UI**

Poll all `RunEvent` values in `LlsApp` and update only the matching profile's status and log. When a discovery refresh releases a target, call `RunRegistry::target_lost` for the matching active profile. Disable edits and deletion only for the running profile. Add per-profile stop controls and ensure stop does not clear the binding.

- [ ] **Step 5: Run runtime tests and commit concurrent execution**

Run `cargo test runtime::` and expect concurrency, stop isolation, duplicate-start, and target-loss tests to pass. Commit with `feat: run task profiles independently`.

## Task 6: End-to-end validation and release build

**Files:**
- Modify: `README.md`
- Modify: `src/app.rs`
- Modify: `src/connections/*`
- Modify: `src/runtime.rs`

- [ ] **Step 1: Run the complete automated test suite**

Run `cargo test`. Expected result is all profile storage, target discovery parsing, binding, and runtime isolation tests pass.

- [ ] **Step 2: Run formatting and static checks**

Run `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings`. Fix findings in touched files and rerun both commands.

- [ ] **Step 3: Build the Windows release executable**

Run `cargo build --release`. Expected output is `target/release/LLS.exe` with no compile errors.

- [ ] **Step 4: Perform a Windows manual connection pass**

With one MuMu instance and one desktop special-edition window open, verify both appear only in their own candidate group. Bind each to a different profile, start both profiles, close one window, and verify only its profile stops and unbinds. Reopen the window and verify it requires a new selection. Repeat with two same-title desktop windows to verify PID/HWND distinction.

- [ ] **Step 5: Update README with the new connection flow**

Document candidate discovery, profile binding, target-loss release, and the Windows release build command. Do not document manual port, PID, or HWND entry because the UI does not provide those fields.

- [ ] **Step 6: Commit the validated integration**

Run `git add README.md src` and commit with `feat: integrate automatic connection workflow`.

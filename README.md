# Taskbar Studio · 任务栏工坊

![Taskbar Studio](docs/images/banner.png)

**用 Rust 写给 Windows 10 经典任务栏的一体化增强工具**

[English](README.en.md) · v0.1.4 · Rust + egui/eframe · Windows 10 x64 · MIT

> Taskbar Studio 把任务栏居中与外观、鼠标增强、系统微调、任务栏大图标以及桌面图标与间距放进同一个轻量常驻程序中。它由常驻核心与按需打开的界面组成，所有外观与注册表改动都会记录原值并支持还原。

## 界面预览

![Taskbar Studio 主界面示意](docs/images/overview.png)

> 图片为**界面示意图 · 演示数据 / UI mockup**，用于展示布局与功能；实际数值以你的系统与配置为准。

## 功能特性

### 居中与动画

- 屏幕居中与**智能居中**：智能模式会避开开始按钮、搜索框、任务栏托盘与工具栏，只在中间的可用区域排布任务栏按钮。
- 支持水平/垂直位置、多显示器配置项、偏移量、边缘留白等布局选项。
- 提供缓出、丝滑、弹性与无动画等动效曲线。
- 可选在全屏应用或任务栏自动隐藏时暂停居中；核心默认以 180 ms 周期跟随任务栏位置与按钮变化。

### 外观

- 风格：默认、纯色、亚克力、毛玻璃、透明。
- 8 色调色板、自定义色调、不透明度与圆角设置。
- **按需应用**：只在启用、切换风格、手动刷新、Explorer 重建任务栏或旧工具冲突状态变化时写入 DWM Accent，不再周期性重刷，退出时还原原值。

### 鼠标增强

- 中键点击任务栏按钮关闭窗口。
- 滚轮行为：不处理 / 切换虚拟桌面 / 调节音量。
- 双击或中键点击任务栏空白区域：不处理 / 显示桌面 / 任务管理器 / 开始菜单 / 切换静音。
- 通过低级鼠标钩子实现，并提供总开关；关闭后不安装鼠标钩子。

### 系统微调

- 任务栏图标合并方式、搜索框、任务视图、资讯和兴趣、任务栏动画、透明效果、时钟显示秒、缩略图等常用开关。
- 任务栏图标大小：标准（24 px）/ 小图标（16 px）/ **大图标（32 px，内置 Hook）**。
- 第一次修改某项前，原值会写入 `registry-backup.json`；可在界面中恢复为首次修改前的状态。

### 桌面图标与间距

- 图标大小：32 / 48 / 64 / 96 px，通过 `IFolderView2` 即时应用。
- 横向与纵向间距独立调节：横向 48–160 px，纵向 96–180 px，提供预设与滑杆。
- 同时写入注册表 `IconSpacing` / `IconVerticalSpacing` 并发送 `LVM_SETICONSPACING`、`LVM_ARRANGE`，随后清除导致图标名称消失的 `LVS_EX_HIDELABELS` 扩展样式并回读实际值。
- 桌面间距写入注册表，首次修改前的值保存在 `registry-backup.json`，可随系统微调快照一起恢复。

### 预设与旧工具接管

- 内置预设：极简居中 / 磨砂玻璃 / 霓虹电竞 / 效率增强。
- 检测并接管 **TaskbarX** 与 **7+ Taskbar Tweaker** 的开机自启，记录可执行文件路径并把原配置备份到数据目录的 `legacy-backup\`。
- 可一键把自启还原给旧工具并重新启动它们；Taskbar Studio 退出时也会还原它对任务栏位置、外观和 Hook 的改动。

### 托盘、自启与诊断

- 托盘菜单：显示主界面 / 暂停居中 / 恢复默认外观 / 退出 Taskbar Studio；左键托盘图标拉起界面。
- 登录自启通过 `HKCU\...\Run` 注册，并以 `--minimized` 启动核心。
- 界面实时显示核心状态；命令行提供 `--icon-status`、`--diagnose`、`--headless`、`--version` 等诊断入口。
- 运行状态写入 `runtime.json`，日志位于数据目录的 `logs\`（`engine.log`、`hook.log`，异常时还会出现 `panic.log`）。

## 工作原理

### 双进程结构

Taskbar Studio 采用「常驻核心 + 按需界面」的拆分方式：

- 核心使用互斥量 `Local\TaskbarStudio.Core` 保证单实例，创建隐藏宿主窗口 `TaskbarStudioHost`，在 STA COM 线程上运行 180 ms 定时器，负责居中、外观、鼠标钩子、托盘、配置热加载与退出恢复；每 500 ms 输出一次运行时快照。
- 界面使用 `Local\TaskbarStudio.Gui` 单实例，打开时读取核心发布的 `runtime.json`，关闭窗口后释放界面占用的内存，核心继续常驻。
- 核心与界面之间通过隐藏窗口消息（`WM_APP_CMD`）与运行时快照通信；核心每 400 ms 检查配置文件变化并热加载。

### 任务栏居中

- 通过 `SetWindowPos` 移动 Explorer 的 `MSTaskListWClass` 任务列表窗口，不子类化 Explorer。
- 使用 `AccessibleObjectFromWindow` + `AccessibleChildren` 枚举真实任务栏按钮，计算按钮跨度与目标位置。
- 智能居中根据 `ReBarWindow32` 中任务列表的可用区间计算中心，避开开始、搜索、托盘与其它工具栏。

### 外观

- 使用 `SetWindowCompositionAttribute` 设置 DWM `AccentPolicy`，实现纯色、亚克力、毛玻璃与透明效果。
- 首次修改前记录原 Accent 参数；退出、恢复默认外观或交给旧工具时还原。

### 内置任务栏大图标 Hook

- `hook\src\lib.rs` 是自研的 Rust DLL，由 `rustc` 独立编译为 `hook\TaskbarStudioHook.dll`，再通过 `include_bytes!` 嵌入主程序（`src\hook_client.rs`），所以仓库不提交 DLL 二进制。
- 只有选择「大图标（32 px）」时才按需注入 `explorer.exe`；标准与小图标档完全不注入。
- Hook 在任务栏 UI 线程中替换 `MulDiv` 的 IAT 槽，把 `MulDiv(24, dpi, 96)` 调整为 32 px；保留原函数指针，关闭、退出或恢复旧工具时还原。其余调用原样转发，不写系统文件、不修改 7+TT 设置。
- 启用/停用后，核心调用 `win::trigger_taskbar_relayout()`：短暂创建并销毁一个约 120×40、带 `WS_EX_APPWINDOW` 的全透明顶层窗口（约 0.4 秒、不抢焦点），触发 Explorer 重新计算任务栏布局。
- Explorer 重启后核心会自动重新注入；核心被强制结束时，DLL 内的 owner 看门狗线程负责把 IAT 槽还原。正常 `--quit-core` 会先停用 Hook 并还原。
- 该 DLL 为自研且未签名，部分安全软件可能给出提示；仅在大图标档启用。

### 桌面图标与标签

- 图标大小通过 `IFolderView2` 设置；间距通过注册表缇值（`-round(px * 1440 / 96)`）加 `LVM_SETICONSPACING` / `LVM_ARRANGE` 即时应用。
- 如果桌面列表带有 `LVS_EX_HIDELABELS (0x20000)` 扩展样式，会在应用间距/大小后清除它并回读 `labels_hidden` 状态，避免图标名称消失。
- 只适配 Windows 10 经典 `SysListView32` 桌面。

### 数据与配置

- 数据目录：`%APPDATA%\Taskbar Studio\`
  - `config.json`：居中、外观、鼠标、预设等设置；写入前会保留 `.bak`。
  - `runtime.json`：核心发布的当前状态快照。
  - `registry-backup.json`：首次修改前的微调注册表原值与桌面间距原值。
  - `logs\`：`engine.log`、`hook.log`、`panic.log`。
  - `legacy-backup\`：接管 TaskbarX / 7+ Taskbar Tweaker 前的自启备份与路径记录。
- 桌面图标间距不写入 `config.json`，而是保存在注册表中并由 `registry-backup.json` 保存首次修改前的值。

## 命令行

```text
TaskbarStudio.exe                             启动核心 + 界面
TaskbarStudio.exe --gui                       只启动/显示界面
TaskbarStudio.exe --background                只启动常驻核心（--minimized / --hidden 等价）
TaskbarStudio.exe --quit-core                 还原任务栏、停用 Hook 并退出核心（--quit 等价）
TaskbarStudio.exe --version                   显示版本
TaskbarStudio.exe --headless --seconds 8      无界面运行指定秒数（--run-seconds 等价）
TaskbarStudio.exe --diagnose                  输出诊断信息
TaskbarStudio.exe --icon-status               桌面图标大小/间距/标签、任务栏大小、Hook 与旧工具状态
TaskbarStudio.exe --set-taskbar-icon-size standard|small|large
TaskbarStudio.exe --set-large-icons on|off
TaskbarStudio.exe --set-desktop-icon-size 32|48|64|96
TaskbarStudio.exe --set-spacing 88 [100]      横向 48–160 px；纵向可省略（沿用当前）
TaskbarStudio.exe --legacy-status             查看旧工具接管状态
TaskbarStudio.exe --takeover-legacy           接管旧工具自启并备份
TaskbarStudio.exe --restore-legacy            把自启还给旧工具并退出核心
```

## 系统要求

- Windows 10 x64 经典任务栏（在 22H2 / 19045 上验证，96 DPI、单显示器）。
- Windows 11 的界面可以启动，但核心功能不适用于 Win11 任务栏。
- 运行已编译的程序不需要额外安装 Rust；从源码构建需要 Rust stable 的 Windows x64 MSVC 工具链。

## 构建

### 1. 编译并嵌入 Hook DLL

修改 `hook\src\lib.rs` 后，先把 Hook 编译成 main 程序期望的 `hook\TaskbarStudioHook.dll`：

```powershell
rustc --edition 2021 --crate-type cdylib -O hook\src\lib.rs -o hook\TaskbarStudioHook.dll
```

Hook 是单文件 Rust 库，不依赖 Cargo 包，只链接系统库。`hook\TaskbarStudioHook.dll` 已在 `.gitignore` 中，不随仓库提交；`src\hook_client.rs` 通过 `include_bytes!("../hook/TaskbarStudioHook.dll")` 在编译期把它嵌入主程序。

### 2. 编译主程序

```powershell
cargo build --release --offline
```

- 产物：`target\release\taskbar-studio.exe`。
- 依赖（见 `Cargo.toml`）：`eframe 0.31.1`（glow + default_fonts）、`serde` / `serde_json`、`windows 0.61`（Shell COM 相关）、`windows-sys 0.59.0`（DWM、GDI、注册表、无障碍、输入与窗口消息等）、构建期 `winresource 0.1.34`。
- release 配置：`opt-level = "s"`、`lto = true`、`codegen-units = 1`、`strip = true`、`panic = "abort"`。
- `cargo build --release --offline` 需要本机 Cargo 缓存中已有所需 crate；第一次构建或缓存不完整时去掉 `--offline` 让 Cargo 下载依赖即可。
- 开发用注入器 `hook\src\inject.rs` 可以单独编译成 `hook\inject.exe` 用于测试，不属于运行时资源，仓库不包含其编译产物。

`build.rs` 只嵌入图标与程序元数据（ProductName、FileDescription、CompanyName、OriginalFilename），不通过 winresource 嵌入 manifest——在部分工具链上后者会产生无效的 side-by-side 配置。

## 仓库结构

```text
src/
  main.rs        入口、核心/界面单实例、CLI、启动子进程
  app.rs         egui 界面（总览、居中与外观、鼠标增强、系统微调、预设、诊断等页面）
  engine.rs      常驻核心：STA COM、隐藏宿主窗口、180 ms 定时器、居中、外观、鼠标钩子、托盘、热加载、统一退出恢复
  msaa.rs        手写 IAccessible 调用：任务栏按钮名称与位置
  desktop.rs     桌面图标大小、横纵间距、IFolderView2、LVM_* 消息、清除 LVS_EX_HIDELABELS
  hook_client.rs 内嵌 Hook DLL 的释放、注入、消息命令、状态查询与重排触发
  win.rs         Win32 封装与 trigger_taskbar_relayout()
  tweaks.rs      系统微调、注册表快照/恢复、Explorer 重启、旧工具接管/恢复、自启、大图标开关
  config.rs      配置结构、预设、JSON 备份、日志、panic 日志
  state.rs       原子状态快照、RuntimeSnapshot、runtime.json
  theme.rs       配色与控件
hook/
  src/lib.rs     注入 DLL（Rust；MulDiv IAT Hook、SHCN 刷新、owner 看门狗、日志）
  src/inject.rs  开发用自测注入器
assets/          应用图标与图标资源
build.rs         嵌入图标与元数据
docs/images/     README 示意图
Cargo.toml / Cargo.lock
THIRD-PARTY-NOTICES.txt / GPL-3.0.txt / LICENSE
```

> 说明：任务栏大图标的释放与注入逻辑在 `src\hook_client.rs`，不存在旧版 README 曾提到的 `src\hook.rs`。`hook\TaskbarStudioHook.dll` 与 `hook\inject.exe` 是编译产物，不在仓库中。

## 已知限制

- 仅支持 Windows 10 经典任务栏；在 Windows 10 22H2（19045）、96 DPI、单显示器环境下验证，多显示器、竖屏、高 DPI 与自动排列桌面的情况未全面验证。
- 大图标固定为 32 px；36–64 px 未开放。任务栏高度保持 40 px 不变，注入的 DLL 未签名，可能触发安全软件提示。
- 中键关闭依赖任务栏按钮名称匹配窗口；对分组按钮或 UWP 应用可能只关闭当前前台窗口。托盘区、跳转列表、拖拽重排等更深的任务栏定制尚未实现。
- 桌面间距仅针对 Windows 10 经典 `SysListView32` 桌面；对非经典桌面或其他外壳不生效。
- 旧工具接管只管理自启与备份；不会删除或修改 TaskbarX / 7+ Taskbar Tweaker 的原目录和原配置。
- 仓库不包含安装包、数字签名或自动更新；发布包与使用说明请见 GitHub Releases（如有）。

## 许可与第三方说明

- **本项目代码**采用 [MIT License](LICENSE)，Copyright (c) 2026 linnahan。
- 第三方组件、参考来源与许可细节以 [`THIRD-PARTY-NOTICES.txt`](THIRD-PARTY-NOTICES.txt) 为准：
  - **TaskbarX**（Chris Andriessen，MIT）——居中与外观功能的设计参考：<https://github.com/ChrisAnd1998/TaskbarX>。
  - **7+ Taskbar Tweaker**（Michael Maltsev / Ramen Software，GPLv3）——v0.1.3 曾使用原版 7+TT 5.15.4 作为独立的大图标助手；**v0.1.4 已不再随附或运行其二进制**，改为本项目自研的 Rust Hook（`hook\src\lib.rs`）。该实现的行为与常量参考了 7+TT 公开源码，仓库保留 `GPL-3.0.txt` 与 `THIRD-PARTY-NOTICES.txt` 作为参考与合规说明；如再分发，请自行核对适用的第三方许可义务：<https://rammichael.com/7-taskbar-tweaker>、<https://github.com/7-Taskbar-Tweaker/7-Taskbar>。
  - **Windhawk** 的 Force Desktop Icon Spacing / Taskbar Size Studio 仅作为思路调研，未采用其代码。
  - Rust 依赖（eframe/egui、serde、windows/windows-sys、winresource 等）按其各自许可（多为 MIT / Apache-2.0）使用。
- 本项目为独立实现，与 TaskbarX、Ramen Software、Windhawk 等项目没有隶属或背书关系。

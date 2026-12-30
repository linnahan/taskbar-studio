# Taskbar Studio

面向 Windows 10（22H2 / 19045）经典任务栏的 Rust 一体化增强工具：把 **TaskbarX 的居中 / 外观 / 动画** 与 **7+ Taskbar Tweaker 的鼠标增强、系统微调** 合成一个软件，并补上双进程轻量常驻、预设、诊断、旧工具和平接管与回滚、桌面图标调节。

> 用户版图文说明（HTML）：见 Releases 附件或本地发布包中的 `使用说明.html`。
> 最新版本：**v0.1.4（内置大图标 Hook 与修复版，2026-12-30）**。

## 当前状态（v0.1.4）

- 版本：**v0.1.4**；最终 EXE：3,805,184 字节，SHA256 `882A6EB30BAAEAF4B8129BEB852BA92D6B3B8...`（完整值见下方“发布记录”）。
- 发布构建：`cargo build --release --offline`，产物 `target\release\taskbar-studio.exe`。
- 验证环境：Windows 10 22H2（19045），1920×1080，96 DPI。
- 安装目录：`%LOCALAPPDATA%\Programs\TaskbarStudio\`（`TaskbarStudio.exe`，登录自启参数 `--minimized`）。
- 桌面快捷方式：`%USERPROFILE%\Desktop\Taskbar Studio.lnk`；便携副本 `%USERPROFILE%\Desktop\Taskbar Studio\`（同版本 exe、`使用说明.html`、`THIRD-PARTY-NOTICES.txt`、`GPL-3.0.txt`、`backup\legacy-manual-backup\`）。
- 用户数据：`%APPDATA%\Taskbar Studio\`（`config.json`、`runtime.json`、`registry-backup.json`、`logs\engine.log`、`logs\hook.log`、`logs\panic.log`（仅异常时）、`legacy-backup\`）。
- 目标机当前生效状态：桌面图标 48px、横纵间距 **88×100 px**、图标名称全部可见；任务栏大图标（32px）居中、亚克力外观；鼠标增强就绪；**不再运行或随附 7+ Taskbar Tweaker 助手**，大图标由主程序内嵌的 Hook DLL 注入 Explorer 任务栏线程实现；原旧工具接管备份与注册表原值备份保留。

### 发布记录

- **v0.1.4（最终版）**：3,805,184 字节，SHA256 `882A6EB30BAAEAF4B8129BEB852BA92D6B3B8F88AF91042DB3ADC1A197FE8467`。
- v0.1.3：3,617,280 字节，SHA256 `21ED59C89F9F67BA6B4229675C39FEFB94E6451CABD8AFCBF276DCED629BBE4A`（历史版本；v0.1.4 已取代）。
- v0.1.2：3,596,288 字节，SHA256 `AD432AA4AA23203FBDF29348F18C2D11498956FD82458AF90A1841D8D5CDF175`。

## v0.1.4 更新：把大图标 Hook 真正集成进来，并修复桌面标签与闪烁

### 1. 内置任务栏大图标 Hook（不再调用 7+TT 助手）

- 用户要求把 7+TT 的能力集成进软件，v0.1.4 新增本项目自己的注入组件：
  - `hook\src\lib.rs` → `hook\TaskbarStudioHook.dll`（约 164 KB，独立编译后嵌入主 EXE 资源段）。
  - 只有选择“大图标（32px）”时才按需注入；标准/小图标完全不注入。
- 工作方式：向 `explorer.exe` 的任务栏 UI 线程注入 `LoadLibraryW`，在任务栏线程替换 `MulDiv` 的 3 个 IAT 槽，把 `MulDiv(24, dpi, 96)` 改为 32px；原指针保留，关闭/退出/恢复旧工具时还原。不写系统文件、不修改 7+TT 设置。
- 关键难点：只改度量不会立即重排按钮。`src\hook_client.rs::sync` 在启用/停用 Hook 后会调用 `src\win.rs::trigger_taskbar_relayout()`：短暂显示一个 120×40、`WS_EX_APPWINDOW` 的全透明小任务栏按钮窗口（约 0.4 秒、不抢焦点、几乎不可见），用“按钮加一减一”触发 Explorer 真正重算布局，再查询 Hook 状态。没有这一步时首次生效会延迟数十秒甚至要手动增删窗口。
- 自愈：Explorer 重启后核心在约 1 秒内重新注入；核心被强杀时，注入的 DLL 的 owner 看门狗线程会自动还原其改写的 IAT（`hook.log` 记录 `restored 3 hook slot(s)`）。正常 `--quit-core` 会先停 Hook、还原后退出。
- 原 7+TT 助手已从安装目录、桌面副本与数据目录中清理，`w10_large_icons=0`；仓库不再随附 7+TT 可执行文件。旧工具接管/恢复仍照常可用（`legacy-backup\` 保留）。

### 2. 修复桌面图标名称消失、间距真正生效

- 之前“桌面图标名称被搞没了”的根因：桌面 `SysListView32` 的扩展样式 `LVS_EX` 中带上了 `LVS_EX_HIDELABELS (0x0002_0000)`；v0.1.4 在应用间距/图标大小后通过 `LVM_SETEXTENDEDLISTVIEWSTYLE` 清掉这一位，并在启动同步后再次检查，实测清除后名称立即恢复。
- 间距改为**横纵独立**：`desktop_spacing_x`（48–160 px，预设 64 / 75 / 88 / 104）、`desktop_spacing_y`（96–180 px，预设 88 / 100 / 112 / 128）；界面“系统微调 → 桌面图标与间距”用两个滑杆，默认 **88×100 px**。命令行 `--set-spacing <横> [纵]`；`--icon-status` 显示 `desktop_spacing=88x100 live_spacing=88x100 labels_hidden=false`。
- 桌面间距通过注册表 `HKCU\Control Panel\Desktop\WindowMetrics`（缇值，96 DPI 下 `-round(px*15)`）加 `LVM_SETICONSPACING` + `LVM_ARRANGE` 即时应用，随后立即清除 `HIDELABELS`；不再出现“数值改了但图标没动”或名称消失。原值（`-1650` 横纵）仍在 `registry-backup.json` 中，可一键恢复快照。

### 3. 修复任务栏周期性闪烁

- 根因是旧版每 2.2 秒无条件重刷一次 DWM Accent（以及 7+TT 助手曾参与刷新）。v0.1.4 删除周期保活，改为仅在“外观开关/风格变化、手动刷新、Explorer 重建任务栏或旧工具冲突状态变化”时应用一次；同时移除 7+TT 助手。
- 目标机与宿主回归中未再观察到周期性闪烁；如仍看到闪烁，请记录发生时机（是否刚切换过风格/Explorer 重启/全屏云桌面切换）以便继续定位。

### 4. 其他 v0.1.4 改动

- `Cargo.toml` 版本 0.1.4；`src\main.rs` 增加 `--icon-status` 中 Hook 状态与标签状态输出。
- `src\desktop.rs`：新增 `clear_hidden_labels()`、`labels_hidden()`；间距写入横纵独立值。
- `src\engine.rs`：启动同步与 Explorer 重启后同时校正桌面间距并清标签；外观只按需应用；Hook 重试与状态维护。
- `src\tweaks.rs`：移除 7+TT 助手管理，改为内置 Hook 开关；`Tweaks::desktop_spacing_x/y` 运行时字段（默认 88/100；实际启动时以注册表 `IconSpacing`/`IconVerticalSpacing` 为准）。
- 安装目录干净：不再含 `helper\`；`dist\TaskbarStudio-0.1.4\` 作为新发布包。

## 历史版本更新（摘要）

- **v0.1.3**：首次加入任务栏大图标 32px（当时通过原版 7+TT 5.15.4 助手）和桌面间距四档；修正大图标度量：图标 24→32px、按钮宽 49→57px、下划线 40→48px，任务栏高度保持 40px。
- **v0.1.2**：任务栏标准/小图标、桌面图标 32/48/64/96 px 即时切换，增加 CLI 图标诊断。
- **v0.1.1**：双进程拆分（常驻核心 + 按需界面），修复托盘/退出崩溃；核心常驻约 12–13 MB。
- **v0.1.0**：首个可运行版本（TaskbarX 风格居中/外观 + 7+TT 风格鼠标/系统微调）。

## 功能清单

| 模块 | 能力 |
|---|---|
| 居中 | 屏幕居中 / 智能居中（避开开始、搜索、托盘与工具区）；水平/垂直、多显示器、偏移、边缘留白、缓出/丝滑/弹性/无动画；默认全屏不暂停；自动隐藏暂停；180 ms 轮询 |
| 外观 | 默认 / 纯色 / 亚克力 / 毛玻璃 / 透明；8 色调色板、自定义色调、不透明度、圆角；**按需应用**，退出还原 Accent 原值 |
| 鼠标增强 | 中键任务栏按钮关闭窗口；滚轮不处理 / 切虚拟桌面 / 调音量；双击/中键空白：不处理 / 显示桌面 / 任务管理器 / 开始菜单 / 切换静音；低级鼠标钩子，总开关 |
| 系统微调 | 图标合并方式、搜索框、任务视图、资讯和兴趣、任务栏动画、透明效果、时钟秒、缩略图；任务栏图标大小 标准 24px / 小图标 16px / **大图标 32px（内置 Hook）** |
| 桌面图标与间距 | 大小 32/48/64/96 px（`IFolderView2`）；间距横 48–160 / 纵 96–180 px（预设 + 滑杆），注册表 + `LVM_SETICONSPACING` 即时应用并清除 `HIDELABELS`；均备份原值、可恢复 |
| 预设 | 极简居中 / 磨砂玻璃 / 霓虹电竞 / 效率增强 |
| 旧工具接管 | 检测并备份 TaskbarX、7+ Taskbar Tweaker 的启动项/进程；记录 exe 路径，一键恢复自启并重启旧工具 |
| 托盘与自启 | 托盘图标：显示主界面 / 暂停居中 / 恢复默认外观 / 退出；左键拉起界面；登录自启（HKCU Run + `--minimized`） |
| 诊断 | 界面显示实时状态；`--icon-status`、`--diagnose`、`--headless`、`runtime.json`、`logs\` 可远程排障 |

## 源码结构

```
src/
  main.rs       入口；核心/界面单实例；--background/--gui/--quit-core；CLI
  app.rs        egui 界面（6 页）、预设、主题、设置保存与热加载
  engine.rs     常驻核心：STA COM、隐藏窗口、180 ms 定时器、居中、外观按需应用、鼠标钩子、托盘、配置热加载、runtime 快照、统一退出恢复
  msaa.rs       手写 IAccessible 调用：任务栏按钮名称/位置
  desktop.rs    桌面图标大小与横纵间距；IFolderView2；LVM_SETICONSPACING/ARRANGE；清除 LVS_EX_HIDELABELS
  hook_client.rs 内置 Hook 的注入、命令、状态查询、重排触发、失败重试
  hook.rs       内嵌 Hook DLL 的释放（运行时解到 %TEMP% 或数据目录）与注入入口
  win.rs        Win32 封装；trigger_taskbar_relayout() 隐藏重排窗口
  tweaks.rs     系统微调、注册表快照/恢复、Explorer 重启、旧工具接管/恢复、自启、内置大图标开关
  config.rs     设置结构/预设/JSON 备份、日志、panic 日志
  state.rs      Shared 原子快照、RuntimeSnapshot、runtime.json
  theme.rs      配色与控件
hook/
  src/lib.rs    注入 DLL（Rust，独立编译；MulDiv IAT 钩子、SHCN 刷新、icon-heartbeat 隐藏窗口、owner 看门狗、日志）
  src/inject.rs 开发用自测注入器（inject.exe）
  TaskbarStudioHook.dll   嵌入主 EXE 的产物（由 hook\src\lib.rs 编译，不随仓库提交）
assets/         应用图标
THIRD-PARTY-NOTICES.txt / GPL-3.0.txt  第三方说明与参考许可
_work/          本地部署/验证脚本、截图与备份（不随仓库提交）
_research/      本地学习资料（TaskbarX 源码、7+TT 帮助/源码核对），不参与编译、不随仓库提交
```

更多细节（Hook 流程、消息、重排窗口、验证命令）见本地 `_work` 与发布附件 `使用说明.html` 第 08 节。

## 编译

工具链：Rust stable（Windows x64 MSVC；v0.1.4 用 rustc 1.101.0 验证）。

```powershell
# 在仓库根目录执行
cargo build --release --offline
# 产物：target\release\taskbar-studio.exe
```

- 依赖：eframe 0.31（glow + default_fonts）、egui、serde/serde_json、windows-sys 0.59、windows 0.62（COM Shell 接口）、winresource（仅 build）。release 配置 `opt-level="s"`、`lto=true`、`codegen-units=1`、`strip=true`、`panic="abort"`，可离线构建。
- `src\hook.rs` 用 `include_bytes!("../hook/TaskbarStudioHook.dll")` 把 Hook DLL 内嵌进主程序。**修改 `hook\src\lib.rs` 后**需先用 rustc 重新生成 `hook\TaskbarStudioHook.dll`，再 `cargo build --release`；Hook 是独立 Rust 文件，不依赖 Cargo 包。
- 本机 Win11 只做编译、界面走查与交互回归；核心引擎、Hook 注入必须在目标 Win10 验证。

## 命令行（摘要）

```text
TaskbarStudio.exe                    启动核心 + 界面
TaskbarStudio.exe --gui              只启动/显示界面
TaskbarStudio.exe --background       只启动常驻核心（--minimized / --hidden 等价）
TaskbarStudio.exe --quit-core        还原任务栏/卸载 Hook并退出核心
TaskbarStudio.exe --version
TaskbarStudio.exe --headless --seconds 8
TaskbarStudio.exe --diagnose
TaskbarStudio.exe --icon-status      桌面图标大小/间距/标签状态、任务栏大小、内置Hook状态、旧工具状态
TaskbarStudio.exe --set-taskbar-icon-size standard|small|large
TaskbarStudio.exe --set-large-icons on|off
TaskbarStudio.exe --set-desktop-icon-size 32|48|64|96
TaskbarStudio.exe --set-spacing 88 [100]   # 横向 48–160；纵向可省略（沿用当前）
TaskbarStudio.exe --legacy-status | --takeover-legacy | --restore-legacy
```

## 关键实现约定

- **居中**：`SetWindowPos` 移动 `MSTaskListWClass` 任务列表窗口，不子类化；`span = last.right - first.left`，目标 `list_left = ideal - (first.left - list_left)`；智能居中基于 `ReBarWindow32` 内任务列表可用区间（开始/搜索/托盘/工具栏外）。
- **按钮枚举**：`AccessibleObjectFromWindow(list, OBJID_WINDOW, IID_IAccessible)` + `AccessibleChildren`，STA COM 线程；真实按钮类 `TaskListThumbnailWnd`，不要递归子窗口。
- **外观**：DWM AccentPolicy（`SetWindowCompositionAttribute`）设置；记录并恢复原值；v0.1.4 起不周期重刷，仅在启用/切换/强制刷新/Explorer 重建任务栏时应用。
- **任务栏大图标（32px）**：
  - Hook DLL 在任务栏 UI 线程替换 `explorer.exe` 的 `MulDiv` IAT（`MulDiv(24,dpi,96) → 32`），并 hook `SHChangeNotify` 的 lock/unlock 以响应 `0x43A` 通知；只处理任务栏线程与指定参数，其余原样转发。
  - 启用/停用后由 `win::trigger_taskbar_relayout()` 短暂创建/销毁一个不可见但 `WS_EX_APPWINDOW` 的顶层窗口，强制 Explorer 重排按钮；实测 `--set-large-icons on/off` 在 0.4 秒内生效（按钮跨度 `245 ↔ 285`，5 个按钮；7 按钮 `343 ↔ 399`；8 按钮 `392 ↔ 456`）。
  - 核心记录并保持注入；`hook.log` 位于 `%APPDATA%\Taskbar Studio\logs\hook.log`。`--icon-status` 可查 `hook_enabled`、宿主 PID 与 Toggle 状态。
  - 退出/关闭大图标/恢复旧工具会发停用命令并还原 IAT；核心被强杀时由 DLL 内 owner 看门狗恢复；Explorer 重启后核心会重新注入。
  - 目前为 **32px 固定档**；40–64px 的 TaskbarSizeStudio 路线未采用；仅在目标 Win10 96 DPI 单屏实测。
- **桌面间距与标签**：写 `IconSpacing`/`IconVerticalSpacing`（`-round(px*1440/96)`，96 DPI 下 75px=`-1125`、88px=`-1320`、100px=`-1500`）；`LVM_SETICONSPACING`（`0x1035`）→ `LVM_ARRANGE`（`0x1016`）→ 清除扩展样式 `LVS_EX_HIDELABELS (0x20000)`（`LVM_SETEXTENDEDLISTVIEWSTYLE` `0x1036`，wParam=mask=lParam=0x20000）；再回读实际间距与 `labels_hidden`。核心启动/Explorer 重建后校正一次。
- **旧工具**：`legacy-backup\state.json` 保存 TaskbarX 启动 lnk、7+TT Run 值与 exe 路径；恢复时重启旧工具。**不再管理 7+TT 助手**；7+TT 设置未启用大图标（`w10_large_icons=0`）。
- **双进程**：核心 `Local\TaskbarStudio.Core`，界面 `Local\TaskbarStudio.Gui`；核心每 180 ms 定时、500 ms 快照、400 ms 配置热加载；隐藏窗口 `TaskbarStudioHost` 接收 `WM_APP_CMD`（显示界面/刷新/退出）。
- **配置**：桌面间距不写入 `config.json`，而是写入注册表，并以 `registry-backup.json` 保存首次修改前的原值；`Tweaks::desktop_spacing_x/y` 是运行时字段（默认 88/100，启动时从注册表回读）。其余界面配置保存前保留 `.bak`。
- **日志**：`engine.log` 追加；`hook.log` 记录注入/刷新/恢复；panic 写 `panic.log`。

## 验证记录（v0.1.4，目标机实机）

| 项目 | 结果 |
|---|---|
| Release 编译 | `cargo build --release --offline` 成功；EXE 3,805,184 字节，SHA256 `882A6EB3…FE8467`；内嵌 Hook DLL 167,936 字节 |
| 内置 Hook 注入与生效 | 停止并卸载 7+TT 助手后，启动核心即注入 `explorer.exe`；无 `7+ Taskbar Tweaker` 进程；`--set-large-icons on` 后 0.4 s 内 `content_span` 245 → 285（5 按钮），窗口截图图标明显为 32px 大图标、按钮宽 57px、下划线 48px（选中 56px）；`off` 后 0.4 s 内回到 245（按钮宽 49、下划线 40），任务栏仍高 40px；期间亚克力、居中与鼠标增强不冲突 |
| 重排修复 | 仅注入/仅发 0x43A 时不会立即重排；改为 `trigger_taskbar_relayout()` 的 `WS_EX_APPWINDOW` 临时窗口后即时生效（曾漏 `WS_EX_APPWINDOW` 的构建无效，已修复） |
| Explorer 重启自愈 | 结束 Explorer 后其自动重启，新进程被核心重新注入（`hook.log` 有第二次注入记录），大图标保持，`--icon-status` `hook_enabled=true` |
| 核心退出/强杀恢复 | `--quit-core` 后 `TaskbarStudio` 进程为 0、Hook 卸载、图标回到标准 49px；核心被强杀后 DLL 看门狗在 `hook.log` 记录 `restored 3 hook slot(s)`，桌面恢复标准图标；再次启动核心自动重新注入 |
| 桌面标签修复 | 根因为桌面列表 `LVS_EX` 带 `0x00020000 (LVS_EX_HIDELABELS)`；在测试脚本中清除该位后 22 个桌面图标名称立刻全部恢复。v0.1.4 每次应用间距/尺寸及启动同步都会清除并核对：`labels_hidden=false`，最终截图所有名称可见 |
| 桌面间距 | 原 110×110（`-1650/-1650`）→ 88×100（`-1320/-1500`）即时生效，越过 Explorer 重启、核心退出/重启、大图标开关循环均保持；实测 88×100 比 75×75 / 100×100 观感更紧凑（列距约 88px、行距约 100px）；`live_spacing=88x100` |
| 外观不再周期重刷 | 删除 2.2 s 无条件重刷；改为按需 + 强制刷新路径；安装后目标机运行期间未再收到“周期性闪烁”复现记录（仍需用户长时间使用确认） |
| 资源占用（最终 release，目标机） | 核心 WS 12.6 MB / Private 3.6 MB；6 秒采样 CPU 0.11%（6 核计，约单核 0.65%）；explorer 注入后约 120.5 MB（注入前 120.3 MB）；界面进程 release 打开时 WS 约 139.5 MB，关闭即释放 |
| 兼容/边界 | 仅 Win10 经典任务栏；Win11 仅界面可开、核心待命；多屏/竖屏/高 DPI 未实测；无代码签名；无自动更新 |

## 已知限制

- 仅支持 Windows 10 经典任务栏（本版在 19045 96 DPI 单屏验证）；Windows 11 不生效。
- 大图标固定 32px（Win10 该注入路线的实际上限）；未开放 36–64px。注入组件为自研未签名 DLL，可能触发安全软件提示；仅在大图标档启用，退出/关闭会卸载还原。任务栏高度保持 40px 不变。
- 桌面间距仅 Win10 经典 `SysListView32` 桌面；多显示器不同 DPI、自动排列开启等情况未全面验证；桌面即时刷新依赖 `LVM_*` 消息。
- 中键关闭依赖按钮名称匹配窗口，对分组/UWP 可能只关当前前台；托盘区/跳转列表/拖拽重排等 7+TT 深度功能未实现。
- 视觉上的“闪烁”如仍出现，可能来自 Explorer 原生刷新或第三方全屏软件切换；本版已移除自身的周期重刷与 7+TT 助手，需要按发生时机进一步定位。
- 旧工具（TaskbarX / 7+TT）原目录未改动，自启已接管，备份在 `legacy-backup\`；可一键恢复。7+TT 的 `w10_large_icons` 已恢复 0，程序不再调用它。
- 无数字签名、无自动更新、无安装包；本工具内部自用。

## 学习来源与许可

- **License**：Taskbar Studio 自身代码采用 MIT License（Copyright (c) 2026 linnahan），详见仓库根目录 `LICENSE`；第三方组件、参考来源与相关许可见 `THIRD-PARTY-NOTICES.txt`。
- **TaskbarX**（Chris Andriessen，MIT）：https://github.com/ChrisAnd1998/TaskbarX —— 源码副本在 `_research/TaskbarX/`。
- **7+ Taskbar Tweaker**（Michael Maltsev / Ramen Software，GPLv3）：https://rammichael.com/7-taskbar-tweaker —— 公开源码 https://github.com/7-Taskbar-Tweaker/7-Taskbar 。v0.1.3 曾用原版 7+TT 5.15.4 作独立大图标助手；**v0.1.4 已不再随附或运行其二进制**，改为本项目自研的内置 Rust Hook（`hook\src\lib.rs`），其行为与常量参考了 7+TT 公开源码（`MulDiv` 24→32、`0x43A` 重载通知、`WS_EX_APPWINDOW` 重排需求、IAT 还原）。`GPL-3.0.txt` 与 `THIRD-PARTY-NOTICES.txt` 随包保留作参考与合规说明；如对外分发，请先自行复核 GPL/许可义务。
- **同类思路**：Windhawk 的 Force Desktop Icon Spacing / Taskbar Size Studio（GreEvil-92）仅作调研；未采用其代码。
- 技术栈：Rust、egui/eframe、windows-sys 0.59、windows 0.62、Win32 文档。

> 说明：`Cargo.toml` 中 `winresource` 仅构建期；`build.rs` 只嵌入图标；清单冲突说明见旧备份与 HTML 文档。

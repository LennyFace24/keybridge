# KeyBridge

把多个键盘变成虚拟 Xbox 360 手柄。家里键盘多、手柄少的时候，每人用一块键盘就能玩本地多人游戏。
游戏只看到手柄，看不到键盘。

Turn keyboards into virtual Xbox 360 controllers for local multiplayer on Windows. The game only sees gamepads.

> **状态：v0.1.1 已发布（用户态分区版）。** 到 [Releases](../../releases/latest) 下载 `KeyBridge_0.1.1_x64-setup.exe`。
> 0.1.1 起不会再建出超过 XInput 位置的虚拟手柄，插着实体手柄时实体手柄不会被挤掉。
> 不想安装的话，把 `KeyBridge.exe` 和 `ViGEmClient.dll` 放在同一个目录里直接运行也行。
> 每次推送后 [Actions](../../actions) 里的流水线会产出同样的东西。
> 最早的 Python 原型留档在 [`prototype/python`](../../tree/prototype/python) 分支。

## 它解决什么问题

多数同屏多人游戏只支持「一个键盘 + 多个手柄」，不支持多个键盘。KeyBridge 在中间做桥接：

```
物理按键 -> 低级键盘钩子（屏蔽 + 采集扫描码）-> 键区引擎（键 -> 玩家/按钮）-> 虚拟手柄（ViGEmBus）-> 游戏
```

接管期间，所有键盘按键在系统层面被吞掉，游戏通过任何方式都读不到，只能读到虚拟手柄。
整条链路是事件驱动的：每来一个按键事件处理一次，手柄状态变了才上报。

## 系统要求

- Windows 10 / 11，64 位
- [ViGEmBus](https://github.com/nefarius/ViGEmBus/releases/tag/v1.22.0) 驱动（虚拟手柄由它提供；1.22.0 是最后一个版本）
- [Microsoft Edge WebView2 运行时](https://developer.microsoft.com/microsoft-edge/webview2/)（Win10 / 11 一般都自带）

## 用法

1. 装 ViGEmBus 驱动，装完重启一次。
2. 运行 `KeyBridge.exe`（安装包只装给当前用户，装它本身不需要管理员权限）。
   第一次启动会请求管理员权限：游戏常以管理员运行，权限不够的钩子收不到它的按键。
3. 在「基本设置」里选玩家数，点「开启接管」。
4. 想打字时按 **Ctrl+Alt+F12** 暂停接管，再按一次恢复。

关掉窗口不会退出：程序留在托盘图标里，左键点图标或右键菜单「打开主窗口」能把它叫回来。
再运行一次 `KeyBridge.exe` 也只是把原来的窗口叫到前面。要完全退出用右键菜单里的「退出 KeyBridge」。

用户配置在 `%APPDATA%\com.lennyface.keybridge\config.json`，只写改过的字段，删掉它就恢复默认。

## 玩法：分区模式

每位玩家用自己键盘上的**不同键区**来区分身份。两块键盘按同一个物理键，算作同一个玩家。

默认键位：

| 玩家 | 左摇杆 | A | B | X | Y | LB / RB | LT / RT | BACK / START |
|---|---|---|---|---|---|---|---|---|
| P1 | W A S D | Space | E | Q | R | F / T | Z / C | CapsLock / Tab |
| P2 | I J K L | H | N | G | Y | U / O | M / Comma | Semicolon / Enter |
| P3 | 小键盘 8 5 4 6 | 小键盘 0 | 2 | 1 | 3 | 7 / 9 | - / + | 小键盘 . / Enter |
| P4 | 方向键 | RCtrl | RShift | RAlt | Apps | Backslash / Quote | 未绑定 | 未绑定 / RWin |

| 热键 | 作用 |
|---|---|
| Ctrl+Alt+F12 | 暂停 / 恢复接管。想打字时先按它 |
| Ctrl+Alt+F11 | 退出桥接 |

热键在钩子里直接生效。就算程序卡住，Ctrl+Alt+F12 也能恢复键盘；Ctrl+Alt+Del 始终可用。
键位和热键都能在界面里改，每个键只能属于一个功能。

### 键名

不区分大小写。完整列表见 [`keymap.rs`](../crates/keybridge-core/src/keymap.rs)：

| 类别 | 键名 |
|---|---|
| 字母、数字 | `A` – `Z`、`0` – `9` |
| 功能键 | `F1` … `F12` |
| 方向键 | `Up` `Down` `Left` `Right` |
| 编辑键 | `Space` `Enter` `Tab` `Backspace` `Esc` `CapsLock` `PrintScreen` `ScrollLock` `Pause` `NumLock` `Insert` `Delete` `Home` `End` `PageUp` `PageDown` |
| 符号 | `Minus` `Equal` `LBracket` `RBracket` `Backtick` `Backslash` `Semicolon` `Quote` `Comma` `Period` `Slash` |
| 修饰键 | `LShift` `RShift` `LCtrl` `RCtrl` `LAlt` `RAlt` `LWin` `RWin` `Apps` |
| 小键盘 | `Numpad0` … `Numpad9` `NumpadEnter` `NumpadPlus` `NumpadMinus` `NumpadDecimal` `NumpadMultiply` `NumpadDivide` |

也认一些常见的别名：`Escape`、`Return`、`Spacebar`、`LeftCtrl` / `RightCtrl`（其它修饰键同理）、`Menu`、
`BackQuote`、`Apostrophe`。热键里还可以直接写 `Ctrl` `Alt` `Shift` `Win`，左右键都算。

## 限制

- **分区模式**：每位玩家的键位不同，两块键盘不能按同一个键。
- 最多 4 个玩家（XInput 上限）。
- **系统最多同时认 4 个手柄，实体和虚拟一起算**：比如插着一个实体手柄时，最多只能有 3 个虚拟的。KeyBridge
  会按还剩的位置来建手柄，并在日志里说明；硬建多余的会把别的手柄挤掉。4 个位置全被占着时桥接不启动，界面会提示。
- 接管期间所有键盘都被屏蔽，想打字必须先暂停接管。
- 改玩家数或键位后，正在运行的游戏可能要重进才会认出手柄。
- 廉价键盘同时按多个键可能冲突。
- 实体手柄不经过桥接，游戏直接识别。
- 带反作弊的网游可能拦截 ViGEmBus 驱动；同屏派对游戏不受影响。

## 为什么现在是分区模式

用户态做不到「按键盘接管」。低级键盘钩子能屏蔽按键，但它先于 Raw Input 执行，屏蔽后 Raw Input 也收不到；
钩子自己又不带「是哪块键盘」的信息；键盘的 HID 集合被系统独占，无法直接读取。
要做到「每块键盘一个玩家、所有人键位相同」，需要自己写内核层的键盘过滤驱动，见[路线图](#路线图)。

## 仓库结构

```
crates/keybridge-core/      核心：按键识别、配置、键区引擎，以及 Windows 上的钩子和虚拟手柄
crates/keybridge-selftest/  自检程序：在一台真机上把整条链路走一遍
src-tauri/                  桌面壳（Tauri 2）：窗口、托盘、单实例、提权
ui/                         界面：原生 HTML / CSS / JS
config/default.json         默认键位
docs/architecture.md        架构说明
.github/workflows/          持续集成
```

## 开发

编译、测试都在 GitHub Actions 上跑（见 `.github/workflows/ci.yml`），本机什么都不用装。
想在本机跑的话需要 [Rust](https://rustup.rs)（版本见 `rust-toolchain.toml`）：

```
cargo test -p keybridge-core      # 核心的单元测试，不需要键盘和驱动
cargo run -p keybridge-selftest   # 自检：需要装好 ViGEmBus，会短暂接管键盘
cargo run -p keybridge-desktop    # 桌面程序
```

`ui/index.html` 可以直接用浏览器打开：没有桌面壳时它会用 `ui/preview.js` 里的假数据演示。

出正式版不用在本机编译：把 `Cargo.toml` 里的版本号改好，打一个 `v` 开头的 tag 推上去就行，
GitHub 会构建并发布到 [Releases](../../releases)：

```
git tag -a v0.2.0 -m "KeyBridge 0.2.0"
git push origin v0.2.0
```

## 路线图

- [x] 用户态分区版的原型（Python，已验证可行）
- [x] 桌面版：Rust + Tauri 2，托盘、键位编辑、单实例、自提权
- [x] 安装包（NSIS）和正式发布：打 tag 自动出 Release
- [ ] 按键盘接管：自研键盘过滤驱动（内核层），所有人键位相同

做成分发给别人安装的驱动，门槛在签名而不在语言：内核驱动必须经微软证明签名才能在开着安全启动的电脑上加载，
而注册硬件开发者计划需要 EV 代码签名证书和企业身份，没有面向个人或开源项目的豁免。

## 致谢

虚拟手柄由 [ViGEmBus](https://github.com/nefarius/ViGEmBus) 驱动提供，客户端库 [ViGEmClient](https://github.com/nefarius/ViGEmClient) 以 MIT 许可随程序分发，原文见 `THIRD-PARTY-NOTICES.txt`。

## 许可证

待定。在确定之前，本仓库的代码保留所有权利。

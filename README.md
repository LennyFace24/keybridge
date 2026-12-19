# KeyBridge

把多个键盘变成虚拟 Xbox 360 手柄。家里键盘多、手柄少的时候，每人用一块键盘就能玩本地多人游戏。
游戏只看到手柄，看不到键盘。

Turn keyboards into virtual Xbox 360 controllers for local multiplayer on Windows. The game only sees gamepads.

> **状态：桌面版（Rust + Tauri）开发中，还没有可安装的版本。**
> 最早的 Python 原型留档在 [`prototype/python`](../../tree/prototype/python) 分支，功能完整，可以先用它。

## 它解决什么问题

多数同屏多人游戏只支持「一个键盘 + 多个手柄」，不支持多个键盘。KeyBridge 在中间做桥接：

```
物理按键 -> 低级键盘钩子（屏蔽 + 采集扫描码）-> 键区状态机（键 -> 玩家/按钮）-> 虚拟手柄（ViGEmBus）-> 游戏
```

接管期间，所有键盘按键在系统层面被吞掉，游戏通过任何方式都读不到，只能读到虚拟手柄。
整条链路是事件驱动的：每来一个按键事件处理一次，手柄状态变了才上报。

## 系统要求

- Windows 10 / 11，64 位
- [ViGEmBus](https://github.com/nefarius/ViGEmBus/releases) 驱动（虚拟手柄由它提供）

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

## 限制

- **分区模式**：每位玩家的键位不同，两块键盘不能按同一个键。
- 最多 4 个玩家（XInput 上限）。
- 接管期间所有键盘都被屏蔽，想打字必须先暂停接管。
- 改玩家数或键位后，正在运行的游戏可能要重进才会认出手柄。
- 廉价键盘同时按多个键可能冲突。
- 实体手柄不经过桥接，游戏直接识别。

## 为什么现在是分区模式

用户态做不到「按键盘接管」。低级键盘钩子能屏蔽按键，但它先于 Raw Input 执行，屏蔽后 Raw Input 也收不到；
钩子自己又不带「是哪块键盘」的信息；键盘的 HID 集合被系统独占，无法直接读取。
要做到「每块键盘一个玩家、所有人键位相同」，需要自己写内核层的键盘过滤驱动，见[路线图](#路线图)。

## 仓库结构

```
crates/keybridge-core/   核心：按键识别、配置、键区引擎，以及 Windows 上的钩子和虚拟手柄
config/default.json      默认键位
.github/workflows/       持续集成
```

## 开发

编译、测试和打包都在 GitHub Actions 上跑（见 `.github/workflows/ci.yml`）。本地开发需要
[Rust](https://rustup.rs)（版本见 `rust-toolchain.toml`）：

```
cargo test -p keybridge-core     # 核心的单元测试，不需要键盘和驱动
```

## 路线图

- [x] 用户态分区版的原型（Python，已验证可行）
- [ ] 桌面版：Rust 重写，带托盘图标、键位编辑和安装包
- [ ] 按键盘接管：自研键盘过滤驱动（内核层），所有人键位相同

做成分发给别人安装的驱动，门槛在签名而不在语言：内核驱动必须经微软证明签名才能在开着安全启动的电脑上加载，
而注册硬件开发者计划需要 EV 代码签名证书和企业身份，没有面向个人或开源项目的豁免。

## 致谢

虚拟手柄由 [ViGEmBus](https://github.com/nefarius/ViGEmBus) 驱动提供，客户端库 [ViGEmClient](https://github.com/nefarius/ViGEmClient) 以 MIT 许可使用。

## 许可证

待定。在确定之前，本仓库的代码保留所有权利。

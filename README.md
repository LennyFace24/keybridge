# KeyBridge

把多个键盘变成虚拟 Xbox 360 手柄的桥接工具。游戏只看到手柄，看不到键盘。

当前是**阶段一：用户态分区版**。每位玩家用自己键盘上的不同键区来区分身份。

## 原理

```
物理按键 -> 低级键盘钩子（屏蔽 + 采集扫描码）-> 键区状态机（键 -> 玩家/按钮）-> 虚拟手柄（ViGEmBus）-> 游戏
```

接管期间，所有键盘按键在系统层面被吞掉，游戏通过任何方式（窗口消息、按键状态、DirectInput、Raw Input）都读不到，
只能读到虚拟手柄。

## 安装

需要 64 位 Python 3.10+，以及 [ViGEmBus](https://github.com/nefarius/ViGEmBus/releases) 驱动。

```
py tools/setup_env.py --check     只读检查环境
py tools/setup_env.py --install   安装 vgamepad 和 ViGEmBus 驱动
```

## 使用：网页界面（推荐）

双击项目目录里的 `KeyBridge.pyw`，不会出现命令行窗口。也可以在终端里运行：

```
py web.py
```

启动后会自动打开 <http://127.0.0.1:8765>（端口被占时自动往后找，以实际打开的地址为准）。
要完全退出：点页面右上角的「退出 KeyBridge」。

页面上可以：

- 开启 / 暂停接管
- 设置玩家数（1 到 4），在日志里显示每个按键
- 编辑键位和热键，保存后立即生效；撞键会提示原因
- 看实时状态：每个玩家的摇杆位置、按住的键，有变化才推送。亮蓝是按住，浅蓝是刚按过
- 看日志、退出

在网页里改的设置保存在 `config/user.json`，命令行方式也会沿用。

| 热键 | 作用 |
|---|---|
| Ctrl+Alt+F12 | 暂停 / 恢复接管。想打字时先按它 |
| Ctrl+Alt+F11 | 退出桥接 |

热键在钩子里直接生效。就算程序卡住，Ctrl+Alt+F12 也能恢复键盘；Ctrl+Alt+Del 始终可用。

启动时会请求管理员权限：游戏如果以管理员运行，普通权限的钩子收不到它的按键。

### 实时状态是怎么推送的

整个链路没有轮询：

- 按键：系统每来一个按键事件就回调一次钩子，键区状态机算出手柄状态，和上一次不同才更新虚拟手柄。
- 网页：实时状态是一条不结束的长连接。桥接里有变化（按键、接管开关、设置、设备插拔、新日志）才推一小段数据，
  没有变化时一个字节都不发。实测从改设置到页面收到是十几毫秒。
- 页面不用 JavaScript：会变的内容（文字、按钮明暗、摇杆位置）都用 CSS 画，推送的就是一小段样式规则，浏览器收到立即生效。

代价：

- 这条连接一直不结束，所以标签页上会一直显示「加载中」。
- 积累到约 2 MB 时页面自动重连一次，屏幕闪一下。
- 连接意外断开时画面会停在上一次的状态，按 F5 刷新即可。

## 使用：命令行

```
py run.py --players 2      启用 P1、P2 两个玩家（默认沿用上次在网页里设的值）
py run.py --list           查看键位预设
py run.py --verbose        启动并打印每个按键事件
```

想看虚拟手柄的输出：运行 `py tools/xinput_probe.py --watch`，或打开系统的 `joy.cpl`。

## 默认键位

| 玩家 | 左摇杆 | A | B | X | Y | LB / RB | LT / RT | BACK / START |
|---|---|---|---|---|---|---|---|---|
| P1 | W A S D | Space | E | Q | R | F / T | Z / C | CapsLock / Tab |
| P2 | I J K L | H | N | G | Y | U / O | M / Comma | Semicolon / Enter |
| P3 | 小键盘 8 5 4 6 | 小键盘 0 | 2 | 1 | 3 | 7 / 9 | - / + | 小键盘 . / Enter |
| P4 | 方向键 | RCtrl | RShift | RAlt | Apps | Backslash / Quote | 未绑定 | 未绑定 / RWin |

完整键名见 `keybridge/keymap.py` 的 `_TABLE`。

### 配置文件

网页里的「键位设置」保存的就是这个格式（`config/user.json`）。命令行可以用 `--config 文件名` 指定别的文件，
文件里的字段会覆盖默认配置的同名字段：

```json
{
  "active_players": 2,
  "hotkeys": {"toggle": ["Ctrl", "Alt", "F12"]},
  "players": [
    {"name": "P1",
     "left_stick": {"up": "W", "down": "S", "left": "A", "right": "D"},
     "buttons": {"A": "Space", "B": "E", "START": "Tab"}},
    {"name": "P2",
     "left_stick": {"up": "I", "down": "K", "left": "J", "right": "L"},
     "buttons": {"A": "H", "B": "N", "START": "Enter"}}
  ]
}
```

- 摇杆可写 `left_stick` / `right_stick`，需要同时给出 up/down/left/right。
- 按钮名：A B X Y LB RB LT RT BACK START LS_CLICK RS_CLICK GUIDE DPAD_UP DPAD_DOWN DPAD_LEFT DPAD_RIGHT。
- 每个键只能属于一个功能，重复会报错。

## 验证脚本

| 命令 | 作用 | 需要人按键 |
|---|---|---|
| `py -m unittest discover tests` | 单元测试 | 否 |
| `py tools/e2e_check.py` | 键区引擎 -> 虚拟手柄 -> XInput 读回 | 否 |
| `py tools/smoke_run.py` | 启动桥接并用软件注入按键走完整条链路 | 否（键盘会被接管约 2 秒） |
| `py tools/web_check.py` | 起真实的网页服务逐项检查（空闲零流量、变化立即推送），并用 Edge 截图 | 否（键盘被挡住不到一秒） |
| `py tools/spike_hook.py --auto` | 实测钩子与 Raw Input 的关系（软件注入） | 否 |
| `py tools/spike_hook.py` | 同上，用物理键盘，结论以此为准 | 是 |

## 限制

- **分区模式**：每位玩家的键位不同。两台键盘按同一个物理键，算作同一个玩家。
- 最多 4 个玩家（XInput 上限）。
- 接管期间所有键盘都被屏蔽，想打字必须先暂停接管。
- 改玩家数或键位后，正在运行的游戏可能要重进才会认出手柄。
- ViGEmBus 自 2023 年停止维护。
- 带反作弊的网游可能拦截该驱动，派对游戏不受影响。
- 廉价键盘同时按多个键可能冲突。
- 实体手柄不经过桥接，游戏直接识别。

## 下一阶段

自研键盘过滤驱动（内核层），实现按键盘接管、所有人键位相同。届时只需替换 `keybridge/hook.py` 这一层按键来源。

为什么用户态做不到按键盘区分：低级钩子能屏蔽按键，但它先于 Raw Input 执行，屏蔽后 Raw Input 也收不到，
钩子自己又不带设备信息；键盘的 HID 集合被系统独占，也无法直接读取。运行 `py tools/spike_hook.py` 可以实测这一点。

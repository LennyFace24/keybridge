"""网页界面的 HTML 渲染。

页面不含 JavaScript，也不轮询。实时状态是一条 HTTP 长连接：页面先收到一副固定的骨架，
之后服务端每有变化就追加一小段样式规则，浏览器收到后立刻生效。
所以所有会变的内容都用 CSS 画出来：文字用 content，摇杆位置用 left/top，明暗用颜色。
后面的规则会覆盖前面的同选择器规则，这正是「原地更新」的原理。
"""
from __future__ import annotations

import html
import time
from collections.abc import Mapping

from .config import MAX_PLAYERS

LIVE_READY = "<!--live-ready-->"  # 初始画面发完后发的标记，测试和自检靠它判断开头结束了
LIVE_LOG_HISTORY = 30  # 新连上时补发最近多少行日志

STICKS = (("LS", "左摇杆"), ("RS", "右摇杆"))
DIRECTIONS = (("UP", "上"), ("DOWN", "下"), ("LEFT", "左"), ("RIGHT", "右"))
BUTTON_GROUPS = (
    ("面键", ("A", "B", "X", "Y")),
    ("肩键与扳机", ("LB", "RB", "LT", "RT")),
    ("功能键", ("BACK", "START")),
    ("摇杆按下", ("LS_CLICK", "RS_CLICK")),
)
BUTTON_LABELS = {
    "A": "A", "B": "B", "X": "X", "Y": "Y", "LB": "LB", "RB": "RB", "LT": "LT", "RT": "RT",
    "BACK": "Back", "START": "Start", "LS_CLICK": "左摇杆按下", "RS_CLICK": "右摇杆按下",
}
FACE_BUTTONS = (("Y", "y"), ("X", "x"), ("B", "b"), ("A", "a"))
SIDE_CHIPS = ("LT", "LB", "RB", "RT", "BACK", "START")

GLOW_ON = "background:#2563eb;border-color:#2563eb;color:#fff"  # 按住
GLOW_RECENT = "background:#bfdbfe;border-color:#60a5fa;color:#1e40af"  # 刚按过
GLOW_OFF = "background:#fff;border-color:#dde3ec;color:#9aa6bb"

CSS = """
*{box-sizing:border-box}
html,body{margin:0;background:#f3f5f8;color:#1d2430;font:15px/1.5 system-ui,"Microsoft YaHei","PingFang SC",sans-serif}
body{padding:16px 20px}
body.frame{padding:10px 12px}
.wrap{max-width:1080px;margin:0 auto}
h1{font-size:20px;margin:0}
h2{font-size:16px;margin:22px 0 8px}
.muted{color:#68738a;font-size:13px}
.bar{display:flex;align-items:center;gap:14px;flex-wrap:wrap}
.card{background:#fff;border:1px solid #dde3ec;border-radius:10px;padding:14px}
form.inline{display:inline}
button{font:inherit;font-weight:600;padding:6px 16px;border-radius:8px;border:1px solid #cfd6e0;background:#fff;color:#1d2430;cursor:pointer}
button:hover{background:#f0f3f8}
button.primary{background:#2563eb;border-color:#2563eb;color:#fff}
button.primary:hover{background:#1d4ed8}
button.danger{color:#dc2626;border-color:#f1b4b4}
.pill{display:inline-block;padding:3px 14px;border-radius:999px;font-size:13px;font-weight:700}
.flash{padding:10px 14px;border-radius:8px;margin:12px 0}
.flash.ok{background:#e3f6ea;color:#15803d}
.flash.err{background:#fdecec;color:#dc2626}
iframe.live{display:block;width:100%;height:410px;border:1px solid #dde3ec;border-radius:10px;background:#f3f5f8}
select,input[type=text]{font:inherit;padding:4px 8px;border:1px solid #cfd6e0;border-radius:6px;background:#fff;color:inherit}
input[type=text]{width:100%}
label{margin-right:12px}
table.keys{width:100%;border-collapse:collapse}
table.keys th,table.keys td{padding:5px 8px;border-bottom:1px solid #e8ecf2;text-align:left}
table.keys th{color:#68738a;font-size:13px}
table.keys tr.section td{background:#f5f7fa;font-weight:600;color:#68738a;font-size:13px;padding-top:10px}
.actions{margin-top:12px;display:flex;gap:10px;align-items:center}
.pads{display:grid;grid-template-columns:repeat(auto-fit,minmax(215px,250px));gap:12px;margin-top:12px}
.pad{border:1px solid #dde3ec;border-radius:10px;padding:10px;background:#fff}
.pad h3{margin:0 0 8px;font-size:15px}
.padbody{display:flex;align-items:center;gap:10px}
.stick{position:relative;flex:none;width:62px;height:62px;border-radius:50%;border:1px solid #dde3ec;background:radial-gradient(circle,#eef1f6 0 58%,#e2e7ef 59%)}
.stick i{position:absolute;width:16px;height:16px;margin:-8px 0 0 -8px;border-radius:50%;background:#9aa6bb;left:50%;top:50%}
.face{display:grid;flex:none;grid-template-columns:repeat(3,26px);grid-template-rows:repeat(3,26px);gap:2px}
.face span{display:flex;align-items:center;justify-content:center;border-radius:50%;border:1px solid #dde3ec;background:#fff;font-size:12px;font-weight:700;color:#9aa6bb}
.face .f.y{grid-area:1/2}.face .f.x{grid-area:2/1}.face .f.b{grid-area:2/3}.face .f.a{grid-area:3/2}
.side{display:grid;flex:1;grid-template-columns:1fr 1fr;gap:4px}
.chip{padding:1px 0;text-align:center;border-radius:6px;border:1px solid #dde3ec;background:#fff;font-size:11px;font-weight:700;color:#9aa6bb}
.pad .keys{margin-top:8px;font-size:13px;color:#68738a}
.logbox{margin-top:12px;height:132px;padding:6px 12px;overflow:hidden;display:flex;border:1px solid #dde3ec;border-radius:10px;background:#fff}
#log{display:flex;flex-direction:column;justify-content:flex-end;width:100%}
#log div{white-space:pre-wrap;font:13px/1.6 Consolas,"Cascadia Mono",monospace}
.time{color:#9aa6bb;margin-right:8px}
"""

_e = html.escape


def page(title: str, body: str, frame: bool = False) -> str:
    cls = ' class="frame"' if frame else ""
    return (
        f'<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">'
        f'<meta name="viewport" content="width=device-width,initial-scale=1">'
        f"<title>{_e(title)} · KeyBridge</title><style>{CSS}</style></head>"
        f"<body{cls}>{body}</body></html>"
    )


# ---- 主页面（静态）----

def index(*, token: str, raw: dict, active_players: int, verbose: bool,
          ok: str = "", error: str = "", submitted: dict | None = None) -> str:
    """主页面：设置、实时状态、键位编辑。会变的东西都在实时状态那条长连接里。"""
    edit = submitted if submitted is not None else raw
    hidden = f'<input type="hidden" name="token" value="{_e(token)}">'
    out = [
        '<div class="wrap">',
        '<header class="bar"><h1>KeyBridge</h1>',
        f'<form method="post" action="/quit" class="inline">{hidden}<button class="danger">退出 KeyBridge</button></form>',
        "</header>",
    ]
    if ok:
        out.append(f'<div class="flash ok">{_e(ok)}</div>')
    if error and submitted is None:
        out.append(f'<div class="flash err">{_e(error)}</div>')

    options = "".join(
        f'<option value="{n}"{" selected" if n == active_players else ""}>{n} 个玩家</option>' for n in range(1, MAX_PLAYERS + 1)
    )
    out.append(
        '<h2>基本设置</h2><div class="card bar">'
        f'<form method="post" action="/settings" class="bar">{hidden}<input type="hidden" name="back" value="/">'
        f"<label>玩家数 <select name=\"players\">{options}</select></label>"
        f'<label><input type="checkbox" name="verbose" value="1"{" checked" if verbose else ""}> 在日志里显示每个按键</label>'
        "<button>应用</button></form></div>"
    )
    out.append(
        '<h2>实时状态 <span class="muted">有变化才推送；亮蓝是按住，浅蓝是刚按过，下面是日志</span></h2>'
        '<iframe src="/live" class="live" title="实时状态与日志"></iframe>'
    )

    hotkeys = edit.get("hotkeys") or {}
    out.append('<h2 id="bindings">键位设置</h2>')
    if error and submitted is not None:
        out.append(f'<div class="flash err">键位没有保存：{_e(error)}</div>')
    out.append(
        '<div class="card"><form method="post" action="/bindings">'
        f'{hidden}<input type="hidden" name="back" value="/">'
        f"{_editor_table(edit)}"
        '<h2>热键</h2><div class="bar">'
        f'<label>暂停 / 恢复接管 <input type="text" name="hotkey-toggle" value="{_e(_hotkey_text(hotkeys, "toggle"))}" autocomplete="off" spellcheck="false"></label>'
        f'<label>退出桥接 <input type="text" name="hotkey-quit" value="{_e(_hotkey_text(hotkeys, "quit"))}" autocomplete="off" spellcheck="false"></label>'
        "</div>"
        '<div class="actions"><button class="primary">保存并应用</button>'
        '<span class="muted">每个键只能属于一个功能，留空表示不绑定。键名见 README。</span></div>'
        "</form>"
        f'<form method="post" action="/reset-bindings" class="inline">{hidden}<input type="hidden" name="back" value="/">'
        '<button>恢复默认键位</button></form></div>'
    )
    out.append("</div>")
    return page("控制台", "".join(out))


def exited() -> str:
    return page("已退出", '<div class="wrap"><div class="flash ok">KeyBridge 已退出，键盘恢复正常，可以关闭这个页面。</div></div>')


# ---- 实时状态（长连接推送）----

def live_open(token: str) -> str:
    """长连接的开头：文档头 + 固定骨架。文档不结束，后面不断追加样式规则和日志。"""
    hidden = f'<input type="hidden" name="token" value="{_e(token)}"><input type="hidden" name="back" value="/live">'
    pads = []
    for index in range(MAX_PLAYERS):
        face = "".join(f'<span class="f {cls}" id="p{index}-{name}">{name}</span>' for name, cls in FACE_BUTTONS)
        chips = "".join(f'<span class="chip" id="p{index}-{chip}">{_e(BUTTON_LABELS[chip])}</span>' for chip in SIDE_CHIPS)
        pads.append(
            f'<div class="pad" id="pad{index}"><h3 id="pn{index}"></h3><div class="padbody">'
            f'<div class="stick" id="st{index}"><i id="dot{index}"></i></div>'
            f'<div class="face">{face}</div><div class="side">{chips}</div></div>'
            f'<div class="keys">按住：<span id="held{index}"></span></div></div>'
        )
    body = (
        '<div class="bar"><span id="pill" class="pill"></span>'
        '<span class="muted">已连接键盘 <b id="kb"></b> 个</span><span id="tips" class="muted"></span>'
        f'<form method="post" action="/takeover" id="toggleform">{hidden}<button id="toggle" type="submit"></button></form>'
        f'<form method="post" action="/start" id="startform">{hidden}<button class="primary" type="submit">启动桥接</button></form>'
        f'</div><div class="pads">{"".join(pads)}</div>'
        '<div class="logbox"><div id="log">'  # 日志和样式都接在文档末尾，所以日志框不闭合
    )
    return (
        '<!doctype html><html lang="zh-CN"><head><meta charset="utf-8">'
        '<meta name="viewport" content="width=device-width,initial-scale=1">'
        f"<title>实时状态 · KeyBridge</title><style>{CSS}</style></head>"
        f'<body class="frame">{body}'
    )


def rules_for(view: dict) -> dict[str, str]:
    """把当前状态翻译成「选择器 -> 样式声明」。每次都给出完整取值，后推的规则才能覆盖先推的。"""
    rules: dict[str, str] = {"#kb::after": _content(str(view["keyboard_count"]))}
    if not view["alive"]:
        rules["#pill"] = "background:#e9edf3;color:#68738a"
        rules["#pill::after"] = _content("桥接没有在运行")
        rules["#tips::after"] = _content(view.get("error") or "点右边的「启动桥接」")
        rules["#toggleform"] = "display:none"
        rules["#startform"] = "display:inline"
        for index in range(MAX_PLAYERS):
            rules[f"#pad{index}"] = "display:none"
        return rules

    snapshot = view["snapshot"]
    on = snapshot["takeover"]
    hotkeys = snapshot.get("hotkeys") or {}
    tips = "　".join(part for part in (
        f"{hotkeys['toggle']} 暂停/恢复" if hotkeys.get("toggle") else "",
        f"{hotkeys['quit']} 退出桥接" if hotkeys.get("quit") else "",
    ) if part)
    rules.update({
        "#pill": "background:#e3f6ea;color:#15803d" if on else "background:#e9edf3;color:#68738a",
        "#pill::after": _content("接管中：键盘已变成手柄" if on else "已暂停：键盘恢复正常打字"),
        "#tips::after": _content(tips),
        "#toggle::after": _content("暂停接管" if on else "开启接管"),
        "#toggle": "background:#fff;border-color:#cfd6e0;color:#1d2430" if on
        else "background:#2563eb;border-color:#2563eb;color:#fff",
        "#toggleform": "display:inline",
        "#startform": "display:none",
    })
    players = snapshot["players"]
    for index in range(MAX_PLAYERS):
        if index >= len(players):
            rules[f"#pad{index}"] = "display:none"
            continue
        player = players[index]
        state = player["state"]
        recent = player["recent_targets"]
        rules[f"#pad{index}"] = "display:block"
        rules[f"#pn{index}::after"] = _content(player["name"])
        rules[f"#dot{index}"] = f"left:{50 + state.lx * 38:.0f}%;top:{50 - state.ly * 38:.0f}%"
        stick_hot = bool(state.lx or state.ly) or any(f"LS_{d}" in recent for d, _ in DIRECTIONS)
        rules[f"#st{index}"] = f"border-color:{'#2563eb' if stick_hot else '#dde3ec'}"
        for button, _cls in FACE_BUTTONS:
            rules[f"#p{index}-{button}"] = _glow(state, recent, button)
        for chip in SIDE_CHIPS:
            rules[f"#p{index}-{chip}"] = _glow(state, recent, chip)
        rules[f"#held{index}::after"] = _content(" + ".join(player["held"]) or "无")
    return rules


def style_block(rules: dict[str, str]) -> str:
    return "<style>" + "".join(f"{selector}{{{decl}}}" for selector, decl in rules.items()) + "</style>"


def changed_rules(sent: dict[str, str], rules: dict[str, str]) -> dict[str, str]:
    """rules 里和上次已发送的不一样的条目。只推这些，没变化的元素浏览器不用重算。"""
    return {selector: decl for selector, decl in rules.items() if sent.get(selector) != decl}


def log_line(stamp: str, text: str) -> str:
    return f'<div><span class="time">{_e(stamp)}</span>{_e(text)}</div>'


def live_reload() -> str:
    """让浏览器重新连一次，用来清掉积累的规则和日志。"""
    return '<meta http-equiv="refresh" content="0;url=/live">'


def recent_timeout(view: dict) -> float | None:
    """离「刚按过」的高亮该消失还有多少秒；没有高亮时返回 None（就一直等事件）。"""
    until = (view.get("snapshot") or {}).get("recent_until")
    if until is None:
        return None
    return max(0.05, until - time.monotonic())


def _content(text: str) -> str:
    return f'content:"{_css_str(text)}"'


def _css_str(text: str) -> str:
    return text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\a ").replace("\r", "")


def _held(state, target: str) -> bool:
    return target in state.buttons or (target == "LT" and state.lt > 0) or (target == "RT" and state.rt > 0)


def _glow(state, recent: set[str], target: str) -> str:
    if _held(state, target):
        return GLOW_ON
    return GLOW_RECENT if target in recent else GLOW_OFF


# ---- 键位编辑表单 ----

def form_to_config(form: Mapping[str, str]) -> dict:
    """把键位编辑表单转成配置字典（键名还是字符串，交给 config.validate 校验）。"""
    players = []
    for index in range(MAX_PLAYERS):
        entry = {"name": f"P{index + 1}"}
        for field, prefix in (("left_stick", "LS"), ("right_stick", "RS")):
            block = {
                d.lower(): form[f"p{index}-{prefix}_{d}"].strip()
                for d, _ in DIRECTIONS
                if form.get(f"p{index}-{prefix}_{d}", "").strip()
            }
            if block:  # 只填了一部分时交给 validate 报错
                entry[field] = block
        buttons = {b: form.get(f"p{index}-{b}", "").strip() for _, group in BUTTON_GROUPS for b in group}
        entry["buttons"] = {b: value for b, value in buttons.items() if value}
        players.append(entry)
    hotkeys = {name: _split_sequence(form.get(f"hotkey-{name}", "")) for name in ("toggle", "quit")}
    return {"players": players, "hotkeys": hotkeys}


def _split_sequence(text: str) -> list[str]:
    return [part.strip() for part in text.split("+") if part.strip()]


def _hotkey_text(hotkeys: dict, name: str) -> str:
    return "+".join(hotkeys.get(name) or [])


def _editor_table(edit: dict) -> str:
    rows = ["<thead><tr><th>功能</th>" + "".join(f"<th>P{i + 1}</th>" for i in range(MAX_PLAYERS)) + "</tr></thead><tbody>"]
    for prefix, title in STICKS:
        rows.append(f'<tr class="section"><td colspan="{MAX_PLAYERS + 1}">{title}</td></tr>')
        for direction, label in DIRECTIONS:
            rows.append(_editor_row(label, prefix, f"{prefix}_{direction}", edit))
    for title, buttons in BUTTON_GROUPS:
        rows.append(f'<tr class="section"><td colspan="{MAX_PLAYERS + 1}">{title}</td></tr>')
        for button in buttons:
            rows.append(_editor_row(BUTTON_LABELS[button], button, button, edit))
    return '<table class="keys">' + "".join(rows) + "</tbody></table>"


def _editor_row(label: str, field: str, target: str, edit: dict) -> str:
    cells = "".join(
        f'<td><input type="text" name="p{index}-{target}" value="{_e(_bound_key(edit, index, field, target))}"'
        ' autocomplete="off" spellcheck="false"></td>'
        for index in range(MAX_PLAYERS)
    )
    return f"<tr><td>{label}</td>{cells}</tr>"


def _bound_key(edit: dict, index: int, field: str, target: str) -> str:
    players = edit.get("players") or []
    entry = players[index] if index < len(players) else {}
    if field in ("LS", "RS"):
        name = "left_stick" if field == "LS" else "right_stick"
        return entry.get(name, {}).get(target.split("_", 1)[1].lower(), "")
    return entry.get("buttons", {}).get(target, "")

// KeyBridge 的界面逻辑。
//
// 不轮询：所有状态都来自 Rust 那边发来的 bridge 事件，事件到了才重画。
// 在浏览器里直接打开这个页面时，用的是 preview.js 里的假后端，只为了看界面。

(() => {
  'use strict';

  const MAX_PLAYERS = 4;
  const MAX_LOG_LINES = 200;
  const DIRECTIONS = [['UP', '上'], ['DOWN', '下'], ['LEFT', '左'], ['RIGHT', '右']];
  const STICKS = [['LS', '左摇杆', 'left_stick'], ['RS', '右摇杆', 'right_stick']];
  const BUTTON_GROUPS = [
    ['面键', ['A', 'B', 'X', 'Y']],
    ['肩键与扳机', ['LB', 'RB', 'LT', 'RT']],
    ['功能键', ['BACK', 'START']],
    ['摇杆按下', ['LS_CLICK', 'RS_CLICK']],
  ];
  const LABELS = {
    A: 'A', B: 'B', X: 'X', Y: 'Y', LB: 'LB', RB: 'RB', LT: 'LT', RT: 'RT',
    BACK: 'Back', START: 'Start', LS_CLICK: '左摇杆按下', RS_CLICK: '右摇杆按下',
  };
  const FACE = [['Y', 'y'], ['X', 'x'], ['B', 'b'], ['A', 'a']];
  const CHIPS = ['LT', 'LB', 'BACK', 'START', 'RB', 'RT'];

  const tauri = window.__TAURI__;
  const backend = tauri
    ? { invoke: tauri.core.invoke, listen: tauri.event.listen }
    : window.__KB_PREVIEW__;

  const state = {
    running: false,
    failure: null,
    takeover: false,
    snapshot: null,
    lastSeq: 0,
    raw: null,
    players: MAX_PLAYERS,
    max_players: MAX_PLAYERS,
    verbose: false,
    admin: true,
    driver: true,
    dll: true,
  };
  const cards = []; // 每个玩家一张卡，下标是玩家编号

  const $ = (id) => document.getElementById(id);

  function element(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  // ---- 实时状态 ----

  function isHeld(pad, target) {
    return pad.buttons.includes(target) || (target === 'LT' && pad.lt > 0) || (target === 'RT' && pad.rt > 0);
  }

  function glow(node, held, recent) {
    node.classList.toggle('on', held);
    node.classList.toggle('recent', !held && recent);
  }

  function buildCard(index) {
    const pad = element('div', 'pad');
    const title = element('h3', '', `P${index + 1}`);
    const body = element('div', 'padbody');
    const sticks = [0, 1].map(() => {
      const node = element('div', 'stick');
      const dot = element('i');
      node.appendChild(dot);
      return { node, dot };
    });
    const face = element('div', 'face');
    const buttons = {};
    for (const [name, cls] of FACE) {
      buttons[name] = element('span', `f ${cls}`, name);
      face.appendChild(buttons[name]);
    }
    body.append(sticks[0].node, face, sticks[1].node);
    const side = element('div', 'side');
    for (const name of CHIPS) {
      buttons[name] = element('span', 'chip', LABELS[name]);
      side.appendChild(buttons[name]);
    }
    const keys = element('div', 'keys');
    keys.appendChild(document.createTextNode('按住：'));
    const held = element('span', 'held', '无');
    keys.appendChild(held);
    pad.append(title, body, side, keys);
    return { pad, title, sticks, buttons, held };
  }

  function renderPads() {
    const box = $('pads');
    const players = state.snapshot ? state.snapshot.players : [];
    if (!players.length) {
      box.replaceChildren(element('div', 'card empty', state.running ? '等桥接发来状态…' : '桥接没有在运行，所以没有手柄。'));
      cards.length = 0;
      return;
    }
    while (cards.length < players.length) {
      const card = buildCard(cards.length);
      cards.push(card);
      box.appendChild(card.pad);
    }
    while (cards.length > players.length) cards.pop().pad.remove();
    players.forEach((player, index) => {
      const card = cards[index];
      const pad = player.state;
      const recent = new Set(player.recent);
      card.title.textContent = player.name;
      [[pad.lx, pad.ly, 'LS'], [pad.rx, pad.ry, 'RS']].forEach(([x, y, prefix], which) => {
        const stick = card.sticks[which];
        stick.dot.style.left = `${50 + x * 36}%`;
        stick.dot.style.top = `${50 - y * 36}%`;
        const moving = x !== 0 || y !== 0 || DIRECTIONS.some(([direction]) => recent.has(`${prefix}_${direction}`));
        stick.node.classList.toggle('hot', moving);
      });
      for (const name of [...FACE.map(([name]) => name), ...CHIPS]) {
        glow(card.buttons[name], isHeld(pad, name), recent.has(name));
      }
      card.held.textContent = player.held.join(' + ') || '无';
    });
  }

  function renderStatus() {
    const pill = $('pill');
    pill.textContent = state.running
      ? (state.takeover ? '接管中：键盘已变成手柄' : '已暂停：键盘恢复正常打字')
      : '桥接没有在运行';
    pill.classList.toggle('on', state.running && state.takeover);
    const toggle = $('toggle');
    toggle.textContent = state.takeover ? '暂停接管' : '开启接管';
    toggle.disabled = !state.running;
    $('keyboards').textContent = state.snapshot ? state.snapshot.keyboards : '–';
    const hotkeys = state.snapshot ? state.snapshot.hotkeys : [];
    const label = (name) => (hotkeys.find(([key]) => key === name) || [])[1] || '';
    const tips = [
      label('toggle') && `${label('toggle')} 暂停 / 恢复`,
      label('quit') && `${label('quit')} 退出`,
    ].filter(Boolean);
    $('tips').textContent = tips.join('　');
  }

  function notice(kind, text, buttons) {
    const box = element('div', `notice ${kind}`);
    box.appendChild(element('span', 'grow', text));
    for (const [label, action] of buttons) {
      const button = element('button', 'small', label);
      button.addEventListener('click', action);
      box.appendChild(button);
    }
    return box;
  }

  function renderNotices() {
    const box = $('notices');
    box.replaceChildren();
    if (!state.driver) {
      box.appendChild(notice('err', '还没有安装 ViGEmBus 驱动，虚拟手柄用不了。', [
        ['打开下载页', () => backend.invoke('open_driver_page')],
        ['我装好了，重新检查', refreshEnvironment],
      ]));
    } else if (!state.dll) {
      box.appendChild(notice('err', '找不到 ViGEmClient.dll：它应该和 KeyBridge.exe 放在一起。', []));
    }
    if (state.failure) {
      box.appendChild(notice('err', `桥接停了：${state.failure}`, [['重新启动桥接', restart]]));
    }
    if (!state.admin) {
      box.appendChild(notice('warn', '当前不是管理员权限：以管理员运行的游戏会收不到按键。', []));
    }
  }

  async function refreshEnvironment() {
    try {
      Object.assign(state, await backend.invoke('environment'));
      renderPlayerOptions(state.max_players);
      renderNotices();
    } catch (error) {
      flash(String(error), 'err');
    }
  }

  // 玩家数下拉框只列出系统还认得下的数量：XInput 一共 4 个位置，实体手柄和虚拟手柄一起算。
  // 当前选着的数量超出了就退到上限；一个位置都不剩时也留着「1 个」，应用时后端会说明原因。
  function renderPlayerOptions(max) {
    const limit = Math.max(1, max);
    const select = $('players');
    const current = Number(select.value) || state.players;
    select.replaceChildren();
    for (let count = 1; count <= limit; count += 1) {
      select.add(new Option(`${count} 个玩家`, String(count)));
    }
    select.value = String(Math.min(current, limit));
  }

  async function restart() {
    try {
      await backend.invoke('restart');
    } catch (error) {
      flash(String(error), 'err');
    }
  }

  let flashTimer = 0;

  function flash(text, kind) {
    $('flash').replaceChildren(element('div', `flash ${kind}`, text));
    clearTimeout(flashTimer);
    flashTimer = setTimeout(() => $('flash').replaceChildren(), 5000);
  }

  // ---- 日志 ----

  function timeOf(atMs) {
    if (!atMs) return '';
    const date = new Date(atMs);
    const two = (value) => String(value).padStart(2, '0');
    return `${two(date.getHours())}:${two(date.getMinutes())}:${two(date.getSeconds())}`;
  }

  function appendLog(line) {
    if (line.seq <= state.lastSeq) return; // 启动时补发的和事件流里的可能重复，按序号去重
    state.lastSeq = line.seq;
    const box = $('log');
    const row = element('div');
    row.appendChild(element('span', 'time', timeOf(line.at_ms)));
    row.appendChild(document.createTextNode(line.text));
    box.appendChild(row);
    while (box.childElementCount > MAX_LOG_LINES) box.firstElementChild.remove();
    box.scrollTop = box.scrollHeight;
  }

  // ---- 事件 ----

  function onEvent(payload) {
    if (payload.State) {
      state.running = true;
      state.failure = null;
      state.takeover = payload.State.takeover;
      state.snapshot = payload.State;
    } else if (payload.Log) {
      appendLog(payload.Log);
    } else if (payload.Stopped) {
      state.running = false;
      state.takeover = false;
      state.snapshot = null;
      state.failure = payload.Stopped.error || '桥接停了，没有说明原因。';
    }
    renderAll();
  }

  function renderAll() {
    renderStatus();
    renderPads();
    renderNotices();
  }

  // ---- 键位编辑 ----

  function boundKey(raw, index, target) {
    const player = (raw && raw.players && raw.players[index]) || {};
    const stick = STICKS.find(([prefix]) => target.startsWith(`${prefix}_`));
    if (stick) {
      const block = player[stick[2]] || {};
      return block[target.slice(3).toLowerCase()] || '';
    }
    return (player.buttons && player.buttons[target]) || '';
  }

  function editorRow(label, target) {
    const row = element('tr');
    row.appendChild(element('td', '', label));
    for (let index = 0; index < MAX_PLAYERS; index += 1) {
      const input = element('input');
      input.type = 'text';
      input.dataset.target = target;
      input.dataset.player = String(index);
      input.value = boundKey(state.raw, index, target);
      input.autocomplete = 'off';
      input.spellcheck = false;
      const cell = element('td');
      cell.appendChild(input);
      row.appendChild(cell);
    }
    return row;
  }

  function editorSection(title) {
    const row = element('tr', 'section');
    const cell = element('td', '', title);
    cell.colSpan = MAX_PLAYERS + 1;
    row.appendChild(cell);
    return row;
  }

  function renderEditor() {
    const head = element('thead');
    const headRow = element('tr');
    headRow.appendChild(element('th', '', '功能'));
    for (let index = 0; index < MAX_PLAYERS; index += 1) headRow.appendChild(element('th', '', `P${index + 1}`));
    head.appendChild(headRow);
    const body = element('tbody');
    for (const [prefix, title] of STICKS) {
      body.appendChild(editorSection(title));
      for (const [direction, label] of DIRECTIONS) body.appendChild(editorRow(label, `${prefix}_${direction}`));
    }
    for (const [title, buttons] of BUTTON_GROUPS) {
      body.appendChild(editorSection(title));
      for (const button of buttons) body.appendChild(editorRow(LABELS[button], button));
    }
    $('bindings').replaceChildren(head, body);
    const hotkeys = (state.raw && state.raw.hotkeys) || {};
    $('hotkey-toggle').value = (hotkeys.toggle || []).join('+');
    $('hotkey-quit').value = (hotkeys.quit || []).join('+');
  }

  function inputOf(index, target) {
    return $('bindings').querySelector(`input[data-player="${index}"][data-target="${target}"]`).value;
  }

  function editorToConfig() {
    const players = [];
    for (let index = 0; index < MAX_PLAYERS; index += 1) {
      const entry = { name: `P${index + 1}`, buttons: {} };
      for (const [prefix, , field] of STICKS) {
        const block = {};
        for (const [direction] of DIRECTIONS) {
          const value = inputOf(index, `${prefix}_${direction}`).trim();
          if (value) block[direction.toLowerCase()] = value;
        }
        if (Object.keys(block).length) entry[field] = block; // 只填了一部分时交给校验报错
      }
      for (const [, buttons] of BUTTON_GROUPS) {
        for (const button of buttons) {
          const value = inputOf(index, button).trim();
          if (value) entry.buttons[button] = value;
        }
      }
      players.push(entry);
    }
    const split = (id) => $(id).value.split('+').map((part) => part.trim()).filter(Boolean);
    return { players, hotkeys: { toggle: split('hotkey-toggle'), quit: split('hotkey-quit') } };
  }

  // ---- 按钮 ----

  $('toggle').addEventListener('click', () => backend.invoke('set_takeover', { on: !state.takeover }));
  $('quit').addEventListener('click', () => backend.invoke('quit'));

  $('apply-settings').addEventListener('click', async () => {
    const players = Number($('players').value);
    const verbose = $('verbose').checked;
    try {
      await backend.invoke('apply_settings', { players, verbose });
      flash('设置已生效', 'ok');
    } catch (error) {
      flash(String(error), 'err');
      refreshEnvironment(); // 多半是手柄的空位变了（比如中途插上了实体手柄），下拉框跟着改
  });

  $('save').addEventListener('click', async () => {
    const raw = editorToConfig();
    try {
      state.raw = await backend.invoke('save_bindings', { raw });
      renderEditor();
      flash('键位已保存并生效', 'ok');
    } catch (error) {
      flash(`键位没有保存：${error}`, 'err'); // 输入框保持原样，改一改再存
    }
  });

  $('reset').addEventListener('click', async () => {
    try {
      state.raw = await backend.invoke('reset_bindings');
      renderEditor();
      flash('已恢复默认键位', 'ok');
    } catch (error) {
      flash(String(error), 'err');
    }
  });

  // ---- 启动 ----

  async function start() {
    // 先挂上监听再要初始状态：中间到的事件先攒着，等初始状态到了再按顺序补上
    const pending = [];
    let booted = false;
    await backend.listen('bridge', (event) => {
      if (booted) onEvent(event.payload);
      else pending.push(event.payload);
    });
    const boot = await backend.invoke('bootstrap');
    Object.assign(state, {
      running: boot.running,
      failure: boot.failure,
      snapshot: boot.snapshot || null,
      takeover: !!(boot.snapshot && boot.snapshot.takeover),
      raw: boot.raw,
      players: boot.players,
      max_players: boot.max_players ?? MAX_PLAYERS,
      verbose: boot.verbose,
      admin: boot.admin,
      driver: boot.driver,
      dll: boot.dll,
    });
    for (const line of boot.log) appendLog(line);
    renderPlayerOptions(state.max_players);
    $('verbose').checked = state.verbose;
    renderEditor();
    booted = true;
    for (const payload of pending) onEvent(payload);
    renderAll();
    if (tauri) await backend.invoke('frontend_ready'); // 第一帧画好了，让窗口亮出来
  }

  start().catch((error) => flash(`界面没能启动：${error}`, 'err'));
})();

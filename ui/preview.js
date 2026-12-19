// 在浏览器里直接打开 index.html 时用的假后端：定时发一些演示事件，只为了看界面长相和试交互。
// 打包进桌面程序时页面上有 window.__TAURI__，这个文件什么都不做。

(() => {
  'use strict';
  if (window.__TAURI__) return;

  const DEFAULT = {
    hotkeys: { toggle: ['Ctrl', 'Alt', 'F12'], quit: ['Ctrl', 'Alt', 'F11'] },
    active_players: 2,
    verbose: false,
    players: [
      {
        name: 'P1',
        left_stick: { up: 'W', down: 'S', left: 'A', right: 'D' },
        buttons: { A: 'Space', B: 'E', X: 'Q', Y: 'R', LB: 'F', RB: 'T', LT: 'Z', RT: 'C', BACK: 'CapsLock', START: 'Tab' },
      },
      {
        name: 'P2',
        left_stick: { up: 'I', down: 'K', left: 'J', right: 'L' },
        buttons: { A: 'H', B: 'N', X: 'G', Y: 'Y', LB: 'U', RB: 'O', LT: 'M', RT: 'Comma', BACK: 'Semicolon', START: 'Enter' },
      },
      {
        name: 'P3',
        left_stick: { up: 'Numpad8', down: 'Numpad5', left: 'Numpad4', right: 'Numpad6' },
        buttons: { A: 'Numpad0', B: 'Numpad2', X: 'Numpad1', Y: 'Numpad3', LB: 'Numpad7', RB: 'Numpad9', LT: 'NumpadMinus', RT: 'NumpadPlus', BACK: 'NumpadDecimal', START: 'NumpadEnter' },
      },
      {
        name: 'P4',
        left_stick: { up: 'Up', down: 'Down', left: 'Left', right: 'Right' },
        buttons: { A: 'RCtrl', B: 'RShift', X: 'RAlt', Y: 'Apps', LB: 'Backslash', RB: 'Quote', START: 'RWin' },
      },
    ],
  };

  const handlers = [];
  const logs = [];
  let seq = 0;
  let running = true;
  let takeover = true;
  let raw = JSON.parse(JSON.stringify(DEFAULT));

  const send = (payload) => handlers.forEach((handler) => handler({ payload }));

  const log = (text) => {
    seq += 1;
    const line = { seq, at_ms: Date.now(), text };
    logs.push(line);
    send({ Log: line });
  };

  const blank = (name) => ({ name, state: { lx: 0, ly: 0, rx: 0, ry: 0, lt: 0, rt: 0, buttons: [] }, held: [], recent: [] });

  const FRAMES = [
    (p) => { p[0].state.ly = 1; p[0].held = ['W']; },
    (p) => { p[0].state.ly = 0.7; p[0].state.lx = 0.7; p[0].held = ['W', 'D']; p[1].state.buttons = ['A']; p[1].held = ['H']; },
    (p) => { p[0].recent = ['LS_UP', 'LS_RIGHT']; p[1].state.buttons = ['A']; p[1].held = ['H']; p[1].recent = ['LS_UP']; },
    (p) => { p[0].state.buttons = ['LT', 'LB']; p[0].state.lt = 1; p[0].held = ['Z', 'F']; p[1].state.rx = 1; p[1].held = ['L']; },
    (p) => { p[0].recent = ['LT', 'LB']; p[1].state.buttons = ['Y', 'START']; p[1].held = ['Y', 'Enter']; },
    (p) => {},
  ];

  let step = 0;
  const snapshot = () => {
    const players = raw.players.slice(0, raw.active_players).map((entry, index) => blank(entry.name || `P${index + 1}`));
    if (running && takeover) FRAMES[step % FRAMES.length](players);
    step += 1;
    return {
      takeover: running && takeover,
      verbose: raw.verbose,
      players,
      keyboards: 2,
      hotkeys: [['toggle', raw.hotkeys.toggle.join('+')], ['quit', raw.hotkeys.quit.join('+')]],
    };
  };

  setInterval(() => send({ State: snapshot() }), 700);

  window.__KB_PREVIEW__ = {
    listen: async (name, handler) => {
      if (name !== 'bridge') throw new Error(`没有这个事件：${name}`);
      handlers.push(handler);
      return () => {};
    },
    invoke: async (command, args) => {
      switch (command) {
        case 'bootstrap':
          log('KeyBridge 已启动：玩家 2 个，已连接键盘 2 个。');
          log('P1  左摇杆 W/A/S/D  A=Space  B=E  X=Q  Y=R  LB=F  RB=T  LT=Z  RT=C  Back=CapsLock  Start=Tab');
          log('P2  左摇杆 I/J/K/L  A=H  B=N  X=G  Y=Y  LB=U  RB=O  LT=M  RT=Comma  Back=Semicolon  Start=Enter');
          log('接管已开启：所有键盘按键被屏蔽，只有热键有效。');
          setTimeout(() => send({ State: snapshot() }), 50);
          return {
            running, failure: null, snapshot: null, log: logs.slice(), raw, players: raw.active_players, verbose: raw.verbose,
            admin: true, driver: true, dll: true, max_players: 3, download: 'https://github.com/nefarius/ViGEmBus/releases/tag/v1.22.0',
          };
        case 'environment':
          return { admin: true, driver: true, dll: true, max_players: 3 };
        case 'set_takeover':
          takeover = args.on;
          log(takeover ? '接管已开启：所有键盘按键被屏蔽，只有热键有效。' : '接管已暂停：键盘恢复正常打字。');
          send({ State: snapshot() });
          return true;
        case 'set_verbose':
          raw.verbose = args.on;
          return true;
        case 'apply_settings':
          raw.active_players = args.players;
          raw.verbose = args.verbose;
          send({ State: snapshot() });
          return null;
        case 'save_bindings': {
          const merged = JSON.parse(JSON.stringify(raw));
          merged.players = args.raw.players;
          merged.hotkeys = args.raw.hotkeys;
          const taken = new Set();
          for (const player of merged.players) {
            const keys = [
              ...Object.values(player.left_stick || {}), ...Object.values(player.right_stick || {}), ...Object.values(player.buttons),
            ].map((key) => key.toLowerCase());
            if (keys.some((key) => taken.has(key))) throw new Error(`键位冲突：${player.name} 用了别的玩家已经在用的键`);
            keys.forEach((key) => taken.add(key));
          }
          raw = merged;
          return raw;
        }
        case 'reset_bindings':
          raw = JSON.parse(JSON.stringify(DEFAULT));
          return raw;
        case 'restart':
        case 'open_driver_page':
        case 'frontend_ready':
        case 'hide_window':
        case 'quit':
          return null;
        default:
          throw new Error(`没有这个命令：${command}`);
      }
    },
  };
})();

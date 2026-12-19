# 给 AI 助手的项目约定

- 本项目不用 Python。代码、工具和脚本一律用 Rust；界面用原生 JS 和 CSS，不引入打包器。
- 不要在本机跑 `cargo build`、`cargo test`、`cargo clippy`。编译交给 GitHub Actions，本机只做 `rustfmt` 排版，
  以及下载 CI 构建出的程序做真机验证（钩子、虚拟手柄这些只能在真实桌面上测）。
- 流水线只能跑在 GitHub 官方托管的 runner 上（`ubuntu-latest`、`windows-latest`）。不接自建 runner；
  CI 里不使用、也不读取本机的任何工具配置（比如 kubectl 的上下文和集群）——那些是公司内部的资源。
- 界面文案、日志和错误信息用简体中文；代码注释用中文；提交信息用英文（Conventional Commits）。
- 按键路径（钩子回调）里不能有耗时操作，也不能有可能卡住的等待。回调只做三件事：判断热键、入队、决定是否屏蔽。
- 任何会接管键盘的测试或工具都必须有硬看门狗，保证出错时键盘一定会恢复。
- 回调里出现 panic 时一律放行按键：宁可漏屏蔽，也不能把键盘锁死。
- 推送后用 `gh run watch` 等流水线结果，用 `gh run view --log-failed` 看失败原因。

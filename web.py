"""KeyBridge 网页界面启动器。

  py web.py                 启动并打开浏览器（默认 4 个玩家）
  py web.py --port 9000     换一个端口
  py web.py --no-browser    不自动打开浏览器
  py web.py --help          全部参数
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from keybridge.web import main  # noqa: E402

if __name__ == "__main__":
    sys.exit(main())

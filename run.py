"""KeyBridge 启动器。

用法：
  py run.py                 4 个玩家
  py run.py --players 2     只启用 P1、P2
  py run.py --list          查看键位预设
  py run.py --help          全部参数
"""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from keybridge.__main__ import main  # noqa: E402

if __name__ == "__main__":
    sys.exit(main())

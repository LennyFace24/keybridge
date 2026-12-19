"""双击这个文件即可启动 KeyBridge 网页界面，不会出现命令行窗口。

启动后会弹出权限确认（游戏若以管理员运行，需要同样的权限才收得到按键），然后自动打开浏览器。
地址是 http://127.0.0.1:8765 ，端口被占时会自动往后找，以实际打开的页面为准。
"""
import ctypes
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from keybridge.web import main  # noqa: E402

MB_ICONERROR = 0x10


def report_failure(reason: str) -> None:
    """没有命令行窗口，出错只能弹框说明。"""
    ctypes.windll.user32.MessageBoxW(
        None,
        f"KeyBridge 没能启动：\n{reason}\n\n"
        "可以在项目目录运行下面的命令检查环境：\n"
        "    py tools/setup_env.py --check",
        "KeyBridge",
        MB_ICONERROR,
    )


if __name__ == "__main__":
    try:
        exit_code = main()
    except Exception as error:  # 没有窗口，不弹框的话错误会被悄悄吞掉
        report_failure(f"{type(error).__name__}: {error}")
    else:
        if exit_code:
            report_failure(f"退出码 {exit_code}")

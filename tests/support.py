"""测试公用的小工具。"""
from keybridge import config as cfg


def default_config() -> dict:
    """只含默认预设的配置，不受 config/user.json 影响。"""
    return cfg.validate(default_raw())


def default_raw() -> dict:
    """默认预设的原始字典（键名还是字符串）。"""
    return cfg._read(cfg.DEFAULT_PATH)

//! 配置：默认键位、用户配置、校验和保存。
//!
//! 配置是一个 JSON 对象。用户文件只写要改的顶层字段，读的时候盖在默认配置上：
//!
//! ```json
//! {
//!   "active_players": 2,
//!   "hotkeys": {"toggle": ["Ctrl", "Alt", "F12"], "quit": ["Ctrl", "Alt", "F11"]},
//!   "players": [
//!     {"name": "P1",
//!      "left_stick": {"up": "W", "down": "S", "left": "A", "right": "D"},
//!      "buttons": {"A": "Space", "B": "E", "START": "Tab"}}
//!   ]
//! }
//! ```

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use serde_json::{Map, Value};

use crate::engine::{Hotkey, Hotkeys, PlayerBinding, BUTTONS, DIRECTIONS, MAX_PLAYERS, STICKS};
use crate::keymap::{key_id, key_name, modifier_group};

/// 内置的默认配置
pub const DEFAULT_JSON: &str = include_str!("../../../config/default.json");

/// 配置有错时带着一句能直接给用户看的话。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

/// 一份校验过的配置。
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// 全部玩家的键位，启用其中前 `active_players` 个
    pub players: Vec<PlayerBinding>,
    pub hotkeys: Hotkeys,
    /// 启用的玩家数，1 到 [`MAX_PLAYERS`]
    pub active_players: usize,
}

impl Config {
    /// 实际启用的玩家。
    pub fn active(&self) -> &[PlayerBinding] {
        &self.players[..self.active_players.min(self.players.len())]
    }
}

/// 内置的默认配置。
pub fn default_raw() -> Value {
    serde_json::from_str(DEFAULT_JSON).expect("内置的默认配置必须是合法的 JSON")
}

/// 内置的默认配置，校验过。
pub fn default_config() -> Config {
    validate(&default_raw()).expect("内置的默认配置必须能通过校验")
}

/// 把 overlay 的顶层字段盖到 base 上（浅合并）。
pub fn merge(base: &mut Value, overlay: Value) {
    if let (Some(base), Some(overlay)) = (base.as_object_mut(), overlay.as_object()) {
        for (key, value) in overlay {
            base.insert(key.clone(), value.clone());
        }
    }
}

/// 读取一个配置文件。文件不存在或内容不合法时返回错误。
pub fn read_file(path: &Path) -> Result<Value, ConfigError> {
    let source = path.display().to_string();
    let text = std::fs::read_to_string(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => ConfigError(format!("找不到配置文件: {source}")),
        _ => ConfigError(format!("读取配置文件 {source} 失败: {error}")),
    })?;
    parse_json(&text, &source)
}

/// 解析一段配置文本，顶层必须是对象。
pub fn parse_json(text: &str, source: &str) -> Result<Value, ConfigError> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| ConfigError(format!("配置文件 {source} 不是合法的 JSON: {error}")))?;
    if !value.is_object() {
        return Err(ConfigError(format!("配置文件 {source} 的顶层必须是对象")));
    }
    Ok(value)
}

/// 默认配置叠加 `path` 上的用户配置后的原始 JSON。文件不存在时就是默认配置。
pub fn load_raw(path: &Path) -> Result<Value, ConfigError> {
    let mut raw = default_raw();
    match std::fs::read_to_string(path) {
        Ok(text) => merge(&mut raw, parse_json(&text, &path.display().to_string())?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(ConfigError(format!(
                "读取配置文件 {} 失败: {error}",
                path.display()
            )));
        }
    }
    Ok(raw)
}

/// 读取并校验：默认配置叠加 `path` 上的用户配置。
pub fn load(path: &Path) -> Result<Config, ConfigError> {
    validate(&load_raw(path)?)
}

/// 把配置写进文件：先写临时文件再替换，免得写到一半时断电留下残缺的配置。
pub fn save(value: &Value, path: &Path) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| {
            ConfigError(format!("创建配置目录 {} 失败: {error}", parent.display()))
        })?;
    }
    let mut text = serde_json::to_string_pretty(value)
        .map_err(|error| ConfigError(format!("配置转成 JSON 失败: {error}")))?;
    text.push('\n');
    let mut temporary = path.as_os_str().to_os_string();
    temporary.push(".tmp");
    let temporary = Path::new(&temporary);
    std::fs::write(temporary, text).map_err(|error| {
        ConfigError(format!(
            "写入配置文件 {} 失败: {error}",
            temporary.display()
        ))
    })?;
    std::fs::rename(temporary, path)
        .map_err(|error| ConfigError(format!("替换配置文件 {} 失败: {error}", path.display())))
}

/// 把 fields 的顶层字段合并进 `path` 上已有的配置（没有就新建），drop 里列的顶层字段先删掉。
///
/// 返回写进去的完整内容。
pub fn update_file(path: &Path, fields: Value, drop: &[&str]) -> Result<Value, ConfigError> {
    let mut existing = if path.exists() {
        read_file(path)?
    } else {
        Value::Object(Map::new())
    };
    if let Some(map) = existing.as_object_mut() {
        for key in drop {
            map.remove(*key);
        }
    }
    merge(&mut existing, fields);
    save(&existing, path)?;
    Ok(existing)
}

/// 校验一份原始配置，把它变成能直接用的 [`Config`]。
pub fn validate(raw: &Value) -> Result<Config, ConfigError> {
    let players_raw = raw
        .get("players")
        .and_then(Value::as_array)
        .filter(|list| (1..=MAX_PLAYERS).contains(&list.len()))
        .ok_or_else(|| ConfigError(format!("players 必须是 1 到 {MAX_PLAYERS} 个玩家的列表")))?;

    let mut players = Vec::new();
    let mut used: HashMap<u32, String> = HashMap::new(); // 键 ID -> 已被谁用在哪个功能上
    for (index, entry) in players_raw.iter().enumerate() {
        let name = match entry.get("name") {
            Some(Value::String(name)) if !name.is_empty() => name.clone(),
            _ => format!("P{}", index + 1),
        };
        let targets = player_targets(entry, &name)?;
        for (target, key) in &targets {
            if let Some(owner) = used.get(key) {
                return Err(ConfigError(format!(
                    "{name} 的 {target} 与 {owner} 都用了键 {}，分区模式下每个键只能属于一个功能",
                    key_name(*key)
                )));
            }
            used.insert(*key, format!("{name} 的 {target}"));
        }
        players.push(PlayerBinding { name, targets });
    }

    let hotkeys_raw = raw.get("hotkeys").and_then(Value::as_object);
    let read_hotkey = |name: &str| -> Result<Hotkey, ConfigError> {
        match hotkeys_raw.and_then(|map| map.get(name)) {
            Some(Value::Array(sequence)) => parse_hotkey(name, sequence),
            _ => Err(ConfigError(format!("热键 {name} 必须是非空的键名列表"))),
        }
    };
    let hotkeys = Hotkeys {
        toggle: read_hotkey("toggle")?,
        quit: read_hotkey("quit")?,
    };

    let active_players = match raw.get("active_players") {
        None => MAX_PLAYERS,
        Some(value) => value
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .filter(|value| (1..=MAX_PLAYERS).contains(value))
            .ok_or_else(|| {
                ConfigError(format!("active_players 必须是 1 到 {MAX_PLAYERS} 的整数"))
            })?,
    };

    Ok(Config {
        players,
        hotkeys,
        active_players,
    })
}

/// 一个玩家的全部绑定：先左右摇杆各四个方向，再是按钮，顺序和配置文件一致。
fn player_targets(entry: &Value, name: &str) -> Result<Vec<(String, u32)>, ConfigError> {
    let mut targets = Vec::new();
    for (field, prefix, _title) in STICKS {
        let Some(block) = binding_block(entry, field, name)? else {
            continue;
        };
        if block.is_empty() {
            continue;
        }
        let complete = block.len() == DIRECTIONS.len()
            && DIRECTIONS
                .iter()
                .all(|(_suffix, key, _label)| block.contains_key(*key));
        if !complete {
            return Err(ConfigError(format!(
                "{name} 的 {field} 需要同时给出 up/down/left/right"
            )));
        }
        for (direction, value) in block {
            targets.push((
                format!("{prefix}_{}", direction.to_ascii_uppercase()),
                binding_key(name, value)?,
            ));
        }
    }
    if let Some(buttons) = binding_block(entry, "buttons", name)? {
        for (button, value) in buttons {
            let button = button.to_ascii_uppercase();
            if !BUTTONS.contains(&button.as_str()) {
                return Err(ConfigError(format!("{name}: 未知按钮 {button}")));
            }
            targets.push((button.clone(), binding_key(name, value)?));
        }
    }
    Ok(targets)
}

/// 配置里的一块绑定表。缺省、null、空串、空数组都当作「没绑定」，其余必须是对象。
fn binding_block<'a>(
    entry: &'a Value,
    field: &str,
    name: &str,
) -> Result<Option<&'a Map<String, Value>>, ConfigError> {
    let Some(value) = entry.get(field) else {
        return Ok(None);
    };
    match value {
        Value::Null => Ok(None),
        Value::Object(map) => Ok(Some(map)),
        Value::String(text) if text.is_empty() => Ok(None),
        Value::Array(list) if list.is_empty() => Ok(None),
        _ => Err(ConfigError(format!("{name} 的 {field} 必须是对象"))),
    }
}

fn binding_key(player: &str, value: &Value) -> Result<u32, ConfigError> {
    let Value::String(name) = value else {
        return Err(ConfigError(format!(
            "{player}: 键名必须是字符串，收到 {value}"
        )));
    };
    key_id(name).ok_or_else(|| ConfigError(format!("{player}: 不认识的键名 {name}")))
}

/// 解析一条热键序列，比如 `["Ctrl", "Alt", "F12"]`：最后一项是触发键，其余是必须按住的修饰键。
///
/// 每一项可以是键名，也可以是修饰键组（`Ctrl`、`Alt`、`Shift`、`Win`，左右任选）。
pub fn parse_hotkey(name: &str, sequence: &[Value]) -> Result<Hotkey, ConfigError> {
    if sequence.is_empty() {
        return Err(ConfigError(format!("热键 {name} 必须是非空的键名列表")));
    }
    let mut mods = Vec::new();
    let mut parts = Vec::new();
    for item in sequence {
        let Value::String(text) = item else {
            return Err(ConfigError(format!(
                "热键 {name}: 键名必须是字符串，收到 {item}"
            )));
        };
        parts.push(text.as_str());
        let keys: HashSet<u32> = match modifier_group(text) {
            Some(group) => group
                .iter()
                .map(|key| key_id(key).expect("修饰键组里的键名必须在键表里"))
                .collect(),
            None => HashSet::from([key_id(text)
                .ok_or_else(|| ConfigError(format!("热键 {name}: 不认识的键名 {text}")))?]),
        };
        mods.push(keys);
    }
    let trigger = mods
        .pop()
        .expect("序列不为空")
        .iter()
        .min()
        .copied()
        .expect("组不为空");
    Ok(Hotkey {
        label: parts.join("+"),
        trigger,
        mods,
    })
}

/// 把配置渲染成给人看的键位表。
pub fn describe(config: &Config) -> String {
    let mut lines = Vec::new();
    for player in &config.players {
        lines.push(format!("{}:", player.name));
        for (_field, prefix, title) in STICKS {
            let parts: Vec<String> = DIRECTIONS
                .iter()
                .filter_map(|(suffix, _key, label)| {
                    player
                        .target(&format!("{prefix}_{suffix}"))
                        .map(|key| format!("{label}={}", key_name(key)))
                })
                .collect();
            let text = if parts.is_empty() {
                "未绑定".to_string()
            } else {
                parts.join("  ")
            };
            lines.push(format!("  {title}  {text}"));
        }
        let rest: Vec<String> = player
            .targets
            .iter()
            .filter(|(target, _key)| !is_stick_target(target))
            .map(|(target, key)| format!("{target}={}", key_name(*key)))
            .collect();
        if !rest.is_empty() {
            lines.push(format!("  按钮  {}", rest.join("  ")));
        }
    }
    lines.push(format!("热键 toggle: {}", config.hotkeys.toggle.label));
    lines.push(format!("热键 quit: {}", config.hotkeys.quit.label));
    lines.join("\n")
}

fn is_stick_target(target: &str) -> bool {
    STICKS.iter().any(|(_field, prefix, _title)| {
        DIRECTIONS
            .iter()
            .any(|(suffix, _key, _label)| target == format!("{prefix}_{suffix}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::key_id;
    use serde_json::json;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("keybridge-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn expect_error(raw: Value, fragment: &str) {
        let error = validate(&raw)
            .err()
            .unwrap_or_else(|| panic!("应该报错，却通过了: {raw}"));
        assert!(
            error.0.contains(fragment),
            "错误信息「{}」里没有「{fragment}」",
            error.0
        );
    }

    #[test]
    fn default_preset_loads_and_is_disjoint() {
        let config = default_config();
        assert_eq!(config.players.len(), 4);
        assert_eq!(config.active_players, 4);
        let mut used: HashMap<u32, String> = HashMap::new();
        for player in &config.players {
            for (target, key) in &player.targets {
                assert!(
                    !used.contains_key(key),
                    "{} 的 {target} 与 {} 重复",
                    player.name,
                    used.get(key).map(String::as_str).unwrap_or("-")
                );
                used.insert(*key, format!("{} 的 {target}", player.name));
            }
        }
        assert_eq!(config.hotkeys.toggle.label, "Ctrl+Alt+F12");
        assert_eq!(config.hotkeys.quit.label, "Ctrl+Alt+F11");
        assert_eq!(config.active().len(), 4);
    }

    #[test]
    fn hotkey_modifier_groups_accept_either_side() {
        let hotkey = parse_hotkey("test", &[json!("Ctrl"), json!("Alt"), json!("F12")]).unwrap();
        assert_eq!(hotkey.trigger, key_id("F12").unwrap());
        assert_eq!(
            hotkey.mods,
            vec![
                HashSet::from([key_id("LCtrl").unwrap(), key_id("RCtrl").unwrap()]),
                HashSet::from([key_id("LAlt").unwrap(), key_id("RAlt").unwrap()]),
            ]
        );
        assert_eq!(hotkey.label, "Ctrl+Alt+F12");
    }

    #[test]
    fn custom_file_overrides_toplevel_fields() {
        let dir = temp_dir("custom");
        let path = dir.join("custom.json");
        std::fs::write(
            &path,
            json!({
                "hotkeys": {"toggle": ["F10"], "quit": ["Ctrl", "F10"]},
                "players": [{
                    "name": "Solo",
                    "left_stick": {"up": "T", "down": "G", "left": "F", "right": "H"},
                    "buttons": {"A": "Space"},
                }],
            })
            .to_string(),
        )
        .unwrap();
        let config = load(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(config.players.len(), 1);
        assert_eq!(config.players[0].target("A"), key_id("Space"));
        assert_eq!(config.hotkeys.toggle.trigger, key_id("F10").unwrap());
    }

    #[test]
    fn duplicate_key_across_players_rejected() {
        expect_error(
            json!({"players": [
                {"left_stick": {"up": "W", "down": "S", "left": "A", "right": "D"}},
                {"left_stick": {"up": "W", "down": "K", "left": "J", "right": "L"}},
            ]}),
            "W",
        );
    }

    #[test]
    fn duplicate_key_within_player_rejected() {
        expect_error(
            json!({"players": [{
                "left_stick": {"up": "W", "down": "S", "left": "A", "right": "D"},
                "buttons": {"A": "W"},
            }]}),
            "W",
        );
    }

    #[test]
    fn unknown_key_and_button_rejected() {
        expect_error(
            json!({"players": [{"buttons": {"A": "NoSuchKey"}}]}),
            "NoSuchKey",
        );
        expect_error(json!({"players": [{"buttons": {"ZAP": "W"}}]}), "ZAP");
        expect_error(
            json!({"players": [{"buttons": {"A": 7}}]}),
            "键名必须是字符串",
        );
    }

    #[test]
    fn incomplete_stick_rejected() {
        expect_error(
            json!({"players": [{"left_stick": {"up": "W"}}]}),
            "up/down/left/right",
        );
    }

    #[test]
    fn too_many_players_rejected() {
        let players: Vec<Value> = (1..6)
            .map(|index| json!({"buttons": {"A": (format!("F{index}"))}}))
            .collect();
        expect_error(json!({"players": players}), "1 到 4");
        expect_error(json!({}), "players 必须是");
    }

    #[test]
    fn update_file_merges_and_drops_fields() {
        let dir = temp_dir("update");
        let path = dir.join("user.json");
        update_file(&path, json!({"active_players": 2}), &[]).unwrap();
        update_file(&path, json!({"hotkeys": {"toggle": ["F10"]}}), &["players"]).unwrap();
        assert_eq!(
            read_file(&path).unwrap(),
            json!({"active_players": 2, "hotkeys": {"toggle": ["F10"]}})
        );
        update_file(&path, json!({}), &["hotkeys"]).unwrap();
        assert_eq!(read_file(&path).unwrap(), json!({"active_players": 2}));
        // 热键回到默认
        assert_eq!(load(&path).unwrap().hotkeys.toggle.label, "Ctrl+Alt+F12");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn active_players_is_read_and_checked() {
        let mut raw = default_raw();
        assert_eq!(validate(&raw).unwrap().active_players, 4);
        raw["active_players"] = json!(2);
        let config = validate(&raw).unwrap();
        assert_eq!(config.active_players, 2);
        assert_eq!(config.active().len(), 2);
        for bad in [json!(0), json!(5), json!("2"), json!(true), json!(2.5)] {
            raw["active_players"] = bad;
            assert!(validate(&raw).is_err(), "{raw}");
        }
    }

    #[test]
    fn bad_hotkey_rejected() {
        expect_error(
            json!({"players": [{"buttons": {"A": "W"}}], "hotkeys": {"toggle": [], "quit": ["F10"]}}),
            "非空",
        );
        expect_error(
            json!({"players": [{"buttons": {"A": "W"}}], "hotkeys": {"toggle": ["Nope"], "quit": ["F10"]}}),
            "Nope",
        );
        expect_error(json!({"players": [{"buttons": {"A": "W"}}]}), "热键 toggle");
    }

    #[test]
    fn merge_only_touches_top_level_fields() {
        let mut base = json!({"a": 1, "nested": {"x": 1}});
        merge(&mut base, json!({"nested": {"y": 2}}));
        assert_eq!(base, json!({"a": 1, "nested": {"y": 2}}));
    }

    #[test]
    fn missing_user_file_means_defaults() {
        let dir = temp_dir("missing");
        let path = dir.join("config.json");
        assert_eq!(load(&path).unwrap(), default_config());
        assert!(read_file(&path).unwrap_err().0.contains("找不到配置文件"));
        std::fs::write(&path, "[1]").unwrap();
        assert!(load(&path).unwrap_err().0.contains("顶层必须是对象"));
        std::fs::write(&path, "{\"players\": [").unwrap();
        assert!(load(&path).unwrap_err().0.contains("不是合法的 JSON"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn names_default_and_targets_keep_file_order() {
        let config = validate(&json!({
            "hotkeys": {"toggle": ["F12"], "quit": ["F11"]},
            "players": [
                {"buttons": {"START": "Tab", "A": "Space"}},
                {
                    "name": "Pad 2",
                    "right_stick": {"left": "F", "up": "R", "down": "V", "right": "G"},
                    "buttons": {"DPAD_UP": "T"},
                },
            ],
        }))
        .unwrap();
        assert_eq!(config.players[0].name, "P1");
        assert_eq!(config.players[1].name, "Pad 2");
        let names: Vec<&str> = config.players[0]
            .targets
            .iter()
            .map(|(target, _key)| target.as_str())
            .collect();
        assert_eq!(names, vec!["START", "A"]);
        let names: Vec<&str> = config.players[1]
            .targets
            .iter()
            .map(|(target, _key)| target.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["RS_LEFT", "RS_UP", "RS_DOWN", "RS_RIGHT", "DPAD_UP"]
        );
    }

    #[test]
    fn describe_lists_sticks_buttons_and_hotkeys() {
        let text = describe(&default_config());
        assert!(
            text.starts_with("P1:\n  左摇杆  上=W  下=S  左=A  右=D\n  右摇杆  未绑定\n"),
            "{text}"
        );
        assert!(
            text.contains("  按钮  A=Space  B=E  X=Q  Y=R  LB=F  RB=T  LT=Z  RT=C  BACK=CapsLock  START=Tab\n"),
            "{text}"
        );
        assert!(
            text.ends_with("热键 toggle: Ctrl+Alt+F12\n热键 quit: Ctrl+Alt+F11"),
            "{text}"
        );
    }
}

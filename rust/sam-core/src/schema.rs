//! Parses Steam's `UserGameStatsSchema_<appid>.bin` into achievement and
//! statistic definitions, with the same fallbacks as the C# manager.

use crate::keyvalue::{KeyValue, Value};

/// Steam's per-game language keys (https://partner.steamgames.com/doc/store/localization/languages).
const KNOWN_LANGUAGES: &[&str] = &[
    "brazilian",
    "bulgarian",
    "czech",
    "danish",
    "dutch",
    "english",
    "finnish",
    "french",
    "german",
    "greek",
    "hungarian",
    "italian",
    "japanese",
    "koreana",
    "norwegian",
    "polish",
    "portuguese",
    "romanian",
    "russian",
    "schinese",
    "spanish",
    "swedish",
    "tchinese",
    "thai",
    "turkish",
    "ukrainian",
    "vietnamese",
];

#[derive(Debug, Clone, PartialEq)]
pub struct AchievementDef {
    pub id: String,
    pub name: String,
    pub description: String,
    pub icon_normal: String,
    pub icon_locked: String,
    pub permission: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IntStatDef {
    pub id: String,
    pub display_name: String,
    pub min: i32,
    pub max: i32,
    pub max_change: Option<i32>,
    pub increment_only: bool,
    pub permission: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FloatStatDef {
    pub id: String,
    pub display_name: String,
    pub min: f32,
    pub max: f32,
    pub max_change: Option<f32>,
    pub increment_only: bool,
    pub average_rate: bool,
    pub permission: i32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StatDef {
    Int(IntStatDef),
    Float(FloatStatDef),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedSchema {
    pub achievements: Vec<AchievementDef>,
    pub stats: Vec<StatDef>,
    pub languages: Vec<String>,
}

/// The schema file exists but has no `stats` block for this app.
#[derive(Debug, Clone, PartialEq)]
pub struct SchemaError {
    pub file_name: String,
    pub game_id: u64,
}

impl std::fmt::Display for SchemaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} does not contain the statistics for app {}.",
            self.file_name, self.game_id
        )
    }
}

/// Resolves a localized string from a `display` language map: requested
/// language, then English, then the node's own value, then `default`.
pub fn localized_string(node: &KeyValue, language: &str, default: &str) -> String {
    let name = node[language].as_string("");
    if !name.is_empty() {
        return name;
    }

    if language != "english" {
        let name = node["english"].as_string("");
        if !name.is_empty() {
            return name;
        }
    }

    let name = node.as_string("");
    if !name.is_empty() {
        return name;
    }

    default.to_string()
}

fn collect_languages(node: &KeyValue, languages: &mut Vec<String>) {
    if !node.valid {
        return;
    }

    for child in &node.children {
        if child.name.is_empty() {
            continue;
        }
        // The schema also carries non-language keys under display nodes
        // (e.g. "token"), which must not end up as a language choice.
        if !KNOWN_LANGUAGES
            .iter()
            .any(|known| known.eq_ignore_ascii_case(&child.name))
        {
            continue;
        }
        if !languages.contains(&child.name) {
            languages.push(child.name.clone());
        }
    }
}

/// Maps the textual `type` value (new schema format) to the Steam enum value.
/// Numeric strings are accepted like `Enum.TryParse` did in C#.
fn parse_type_name(text: &str) -> i32 {
    match text.trim().to_ascii_lowercase().as_str() {
        "integer" | "int" => 1,
        "float" => 2,
        "averagerate" => 3,
        "achievements" => 4,
        "groupachievements" => 5,
        other => other.parse::<i32>().unwrap_or(0),
    }
}

fn node_is_string(node: &KeyValue) -> bool {
    matches!(node.value, Some(Value::String(_)))
}

pub fn parse_schema(
    root: &KeyValue,
    game_id: u64,
    file_name: &str,
    display_language: &str,
) -> Result<ParsedSchema, SchemaError> {
    let game_key = game_id.to_string();
    let stats = &root[game_key.as_str()]["stats"];
    if !stats.valid {
        return Err(SchemaError {
            file_name: file_name.to_string(),
            game_id,
        });
    }

    let mut schema = ParsedSchema::default();
    for stat in &stats.children {
        if !stat.valid {
            continue;
        }

        let type_node = &stat["type"];
        let mut stat_type = if type_node.valid && node_is_string(type_node) {
            parse_type_name(type_node.as_str().unwrap_or(""))
        } else {
            0
        };

        // Old schema format: type_int or a numeric type node.
        if stat_type == 0 {
            let type_int_node = &stat["type_int"];
            stat_type = if type_int_node.valid {
                type_int_node.as_integer(0)
            } else {
                type_node.as_integer(0)
            };
        }

        match stat_type {
            1 => {
                let id = stat["name"].as_string("");
                let display_name = &stat["display"]["name"];
                collect_languages(display_name, &mut schema.languages);
                let name = localized_string(display_name, display_language, &id);
                let max_change = &stat["maxchange"];
                schema.stats.push(StatDef::Int(IntStatDef {
                    id,
                    display_name: name,
                    min: stat["min"].as_integer(i32::MIN),
                    max: stat["max"].as_integer(i32::MAX),
                    max_change: max_change.valid.then(|| max_change.as_integer(0)),
                    increment_only: stat["incrementonly"].as_boolean(false),
                    permission: stat["permission"].as_integer(0),
                }));
            }
            2 | 3 => {
                let id = stat["name"].as_string("");
                let display_name = &stat["display"]["name"];
                collect_languages(display_name, &mut schema.languages);
                let name = localized_string(display_name, display_language, &id);
                let max_change = &stat["maxchange"];
                schema.stats.push(StatDef::Float(FloatStatDef {
                    id,
                    display_name: name,
                    min: stat["min"].as_float(f32::MIN),
                    max: stat["max"].as_float(f32::MAX),
                    max_change: max_change.valid.then(|| max_change.as_float(0.0)),
                    increment_only: stat["incrementonly"].as_boolean(false),
                    average_rate: stat_type == 3,
                    permission: stat["permission"].as_integer(0),
                }));
            }
            4 | 5 => {
                for bits in stat
                    .children
                    .iter()
                    .filter(|child| child.name.eq_ignore_ascii_case("bits"))
                {
                    if !bits.valid {
                        continue;
                    }
                    for bit in &bits.children {
                        let id = bit["name"].as_string("");
                        let display_name = &bit["display"]["name"];
                        let display_desc = &bit["display"]["desc"];
                        collect_languages(display_name, &mut schema.languages);
                        collect_languages(display_desc, &mut schema.languages);
                        schema.achievements.push(AchievementDef {
                            name: localized_string(display_name, display_language, &id),
                            description: localized_string(display_desc, display_language, ""),
                            icon_normal: bit["display"]["icon"].as_string(""),
                            icon_locked: bit["display"]["icon_gray"].as_string(""),
                            permission: bit["permission"].as_integer(0),
                            id,
                        });
                    }
                }
            }
            _ => {
                // Unknown stat type: skip it instead of aborting the whole schema.
            }
        }
    }

    schema
        .languages
        .sort_by_key(|language| language.to_lowercase());
    Ok(schema)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name: &str, value: &str) -> KeyValue {
        KeyValue {
            name: name.to_string(),
            value: Some(Value::String(value.to_string())),
            children: Vec::new(),
            valid: true,
        }
    }

    fn int(name: &str, value: i32) -> KeyValue {
        KeyValue {
            name: name.to_string(),
            value: Some(Value::Int32(value)),
            children: Vec::new(),
            valid: true,
        }
    }

    fn group(name: &str, children: Vec<KeyValue>) -> KeyValue {
        KeyValue {
            name: name.to_string(),
            value: None,
            children,
            valid: true,
        }
    }

    fn sample_schema() -> KeyValue {
        let display = |name: &str| {
            group(
                "name",
                vec![
                    text("english", name),
                    text("french", "Nom français"),
                    text("token", "not a language"),
                ],
            )
        };
        let stat_int = group(
            "stat0",
            vec![
                text("type", "Integer"),
                text("name", "INT_STAT"),
                group("display", vec![display("Kills")]),
                int("min", 0),
                int("max", 100),
                int("maxchange", 5),
                int("incrementonly", 1),
                int("permission", 0),
            ],
        );
        let stat_rate = group(
            "stat1",
            vec![
                text("type", "AverageRate"),
                text("name", "RATE_STAT"),
                int("min", 0),
                int("max", 10),
                text("default", "ignored"),
            ],
        );
        let bit = group(
            "bit0",
            vec![
                text("name", "ACH_ONE"),
                group(
                    "display",
                    vec![
                        display("First blood"),
                        group("desc", vec![text("english", "Kill something.")]),
                        text("icon", "one.jpg"),
                        text("icon_gray", "one_gray.jpg"),
                        text("hidden", "1"),
                    ],
                ),
            ],
        );
        let stat_achievements = group(
            "stat2",
            vec![
                text("type", "Achievements"),
                text("name", "GROUP"),
                group("bits", vec![bit]),
            ],
        );
        let unknown = group(
            "stat3",
            vec![text("type", "SomethingUnknown"), text("name", "WEIRD")],
        );
        let old_int = group(
            "stat4",
            vec![text("type_int", "1"), text("name", "OLD_INT")],
        );
        let old_float = group("stat5", vec![int("type", 2), text("name", "OLD_FLOAT")]);
        group(
            "root",
            vec![group(
                "480",
                vec![group(
                    "stats",
                    vec![
                        stat_int,
                        stat_rate,
                        stat_achievements,
                        unknown,
                        old_int,
                        old_float,
                    ],
                )],
            )],
        )
    }

    #[test]
    fn parses_all_stat_kinds() {
        let root = sample_schema();
        let schema = parse_schema(&root, 480, "UserGameStatsSchema_480.bin", "english").unwrap();

        assert_eq!(schema.stats.len(), 4);
        match &schema.stats[0] {
            StatDef::Int(stat) => {
                assert_eq!(stat.id, "INT_STAT");
                assert_eq!(stat.display_name, "Kills");
                assert_eq!(stat.min, 0);
                assert_eq!(stat.max, 100);
                assert_eq!(stat.max_change, Some(5));
                assert!(stat.increment_only);
            }
            other => panic!("expected integer stat, got {other:?}"),
        }
        match &schema.stats[1] {
            StatDef::Float(stat) => {
                assert_eq!(stat.id, "RATE_STAT");
                assert!(stat.average_rate);
                assert_eq!(stat.min, 0.0);
                assert_eq!(stat.max, 10.0);
                assert_eq!(stat.display_name, "RATE_STAT");
            }
            other => panic!("expected float stat, got {other:?}"),
        }
        match &schema.stats[2] {
            StatDef::Int(stat) => assert_eq!(stat.id, "OLD_INT"),
            other => panic!("expected old integer stat, got {other:?}"),
        }
        match &schema.stats[3] {
            StatDef::Float(stat) => assert_eq!(stat.id, "OLD_FLOAT"),
            other => panic!("expected old float stat, got {other:?}"),
        }

        assert_eq!(schema.achievements.len(), 1);
        let achievement = &schema.achievements[0];
        assert_eq!(achievement.id, "ACH_ONE");
        assert_eq!(achievement.name, "First blood");
        assert_eq!(achievement.description, "Kill something.");
        assert_eq!(achievement.icon_normal, "one.jpg");
        assert_eq!(achievement.icon_locked, "one_gray.jpg");
        assert_eq!(achievement.permission, 0);

        // "token" under a display node is not a language.
        assert_eq!(schema.languages, vec!["english", "french"]);
    }

    #[test]
    fn localizes_and_falls_back_to_the_id() {
        let root = sample_schema();
        let french = parse_schema(&root, 480, "schema.bin", "french").unwrap();
        match &french.stats[0] {
            StatDef::Int(stat) => assert_eq!(stat.display_name, "Nom français"),
            other => panic!("expected integer stat, got {other:?}"),
        }
        assert_eq!(french.achievements[0].name, "Nom français");
        // No French description: English wins.
        assert_eq!(french.achievements[0].description, "Kill something.");

        let german = parse_schema(&root, 480, "schema.bin", "german").unwrap();
        match &german.stats[0] {
            StatDef::Int(stat) => assert_eq!(stat.display_name, "Kills"),
            other => panic!("expected integer stat, got {other:?}"),
        }
    }

    #[test]
    fn reports_missing_stats_block() {
        let root = group("root", vec![group("480", vec![text("name", "x")])]);
        let error = parse_schema(&root, 480, "schema.bin", "english").unwrap_err();
        assert_eq!(error.file_name, "schema.bin");
        assert_eq!(error.game_id, 480);
        assert!(error
            .to_string()
            .contains("does not contain the statistics for app 480"));
    }

    #[test]
    fn skips_unknown_stat_types() {
        let root = group(
            "root",
            vec![group(
                "7",
                vec![group(
                    "stats",
                    vec![group(
                        "weird",
                        vec![text("type", "Mystery"), text("name", "X")],
                    )],
                )],
            )],
        );
        let schema = parse_schema(&root, 7, "schema.bin", "english").unwrap();
        assert!(schema.stats.is_empty());
        assert!(schema.achievements.is_empty());
    }
}

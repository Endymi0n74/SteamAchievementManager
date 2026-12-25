//! Reader for Steam's binary KeyValues format (stats schema files).

use std::fmt;
use std::ops::Index;
use std::path::Path;
use std::sync::OnceLock;

const TYPE_NONE: u8 = 0;
const TYPE_STRING: u8 = 1;
const TYPE_INT32: u8 = 2;
const TYPE_FLOAT32: u8 = 3;
const TYPE_POINTER: u8 = 4;
#[cfg(test)]
const TYPE_WIDESTRING: u8 = 5;
const TYPE_COLOR: u8 = 6;
const TYPE_UINT64: u8 = 7;
const TYPE_END: u8 = 8;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    String(String),
    Int32(i32),
    Float32(f32),
    UInt64(u64),
    /// Color and Pointer nodes are stored as unsigned 32-bit values.
    UInt32(u32),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::String(text) => f.write_str(text),
            Value::Int32(value) => write!(f, "{value}"),
            Value::Float32(value) => write!(f, "{value}"),
            Value::UInt64(value) => write!(f, "{value}"),
            Value::UInt32(value) => write!(f, "{value}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct KeyValue {
    pub name: String,
    pub value: Option<Value>,
    pub children: Vec<KeyValue>,
    pub valid: bool,
}

impl KeyValue {
    fn node(name: String) -> Self {
        Self {
            name,
            value: None,
            children: Vec::new(),
            valid: true,
        }
    }

    /// Shared invalid node, returned when a key does not exist. Its accessors
    /// hand back their default, like the C# `_Invalid` singleton.
    pub fn invalid() -> &'static KeyValue {
        static INVALID: OnceLock<KeyValue> = OnceLock::new();
        INVALID.get_or_init(|| Self {
            name: "<invalid>".to_string(),
            value: None,
            children: Vec::new(),
            valid: false,
        })
    }

    /// Loads a schema file. Returns None when the file is missing, unreadable
    /// or truncated (same contract as `KeyValue.LoadAsBinary`).
    pub fn load(path: &Path) -> Option<KeyValue> {
        let data = std::fs::read(path).ok()?;
        KeyValue::parse(&data)
    }

    /// Parses a complete binary KeyValues document (a root object terminated
    /// by an End marker, with no trailing bytes).
    pub fn parse(data: &[u8]) -> Option<KeyValue> {
        let mut reader = Reader { data, pos: 0 };
        let root = parse_object(&mut reader, "<root>".to_string())?;
        (reader.pos == data.len()).then_some(root)
    }

    /// First child matching `key` (case-insensitive). Real schema files can
    /// repeat a key at the same level; the first one wins and a missing key
    /// yields the shared invalid node.
    pub fn get(&self, key: &str) -> &KeyValue {
        self.children
            .iter()
            .find(|child| child.name.eq_ignore_ascii_case(key))
            .unwrap_or_else(|| KeyValue::invalid())
    }

    pub fn as_str(&self) -> Option<&str> {
        if !self.valid {
            return None;
        }
        match &self.value {
            Some(Value::String(text)) => Some(text),
            _ => None,
        }
    }

    pub fn as_string(&self, default: &str) -> String {
        if !self.valid {
            return default.to_string();
        }
        match &self.value {
            None => default.to_string(),
            Some(value) => value.to_string(),
        }
    }

    pub fn as_integer(&self, default: i32) -> i32 {
        if !self.valid {
            return default;
        }
        match &self.value {
            Some(Value::String(text)) => text.parse().unwrap_or(default),
            Some(Value::Int32(value)) => *value,
            Some(Value::Float32(value)) => *value as i32,
            Some(Value::UInt64(value)) => (*value & 0xFFFF_FFFF) as i32,
            _ => default,
        }
    }

    pub fn as_float(&self, default: f32) -> f32 {
        if !self.valid {
            return default;
        }
        match &self.value {
            Some(Value::String(text)) => text.parse().unwrap_or(default),
            Some(Value::Int32(value)) => *value as f32,
            Some(Value::Float32(value)) => *value,
            Some(Value::UInt64(value)) => (*value & 0xFFFF_FFFF) as f32,
            _ => default,
        }
    }

    pub fn as_boolean(&self, default: bool) -> bool {
        if !self.valid {
            return default;
        }
        match &self.value {
            Some(Value::String(text)) => text.parse::<i32>().map(|v| v != 0).unwrap_or(default),
            Some(Value::Int32(value)) => *value != 0,
            Some(Value::Float32(value)) => (*value as i32) != 0,
            Some(Value::UInt64(value)) => *value != 0,
            _ => default,
        }
    }
}

impl Index<&str> for KeyValue {
    type Output = KeyValue;

    fn index(&self, key: &str) -> &KeyValue {
        self.get(key)
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn read_u8(&mut self) -> Option<u8> {
        let byte = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(byte)
    }

    fn read_bytes(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(count)?;
        let slice = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }

    /// UTF-8 string up to the next NUL byte.
    fn read_cstr(&mut self) -> Option<String> {
        let rest = self.data.get(self.pos..)?;
        let length = rest.iter().position(|&b| b == 0)?;
        let text = String::from_utf8_lossy(&rest[..length]).into_owned();
        self.pos += length + 1;
        Some(text)
    }
}

fn parse_object(reader: &mut Reader, name: String) -> Option<KeyValue> {
    let mut object = KeyValue::node(name);
    loop {
        let kind = reader.read_u8()?;
        if kind == TYPE_END {
            break;
        }

        let child_name = reader.read_cstr()?;
        let child = match kind {
            TYPE_NONE => parse_object(reader, child_name)?,
            TYPE_STRING => {
                let mut node = KeyValue::node(child_name);
                node.value = Some(Value::String(reader.read_cstr()?));
                node
            }
            TYPE_INT32 => {
                let mut node = KeyValue::node(child_name);
                let bytes: [u8; 4] = reader.read_bytes(4)?.try_into().ok()?;
                node.value = Some(Value::Int32(i32::from_le_bytes(bytes)));
                node
            }
            TYPE_FLOAT32 => {
                let mut node = KeyValue::node(child_name);
                let bytes: [u8; 4] = reader.read_bytes(4)?.try_into().ok()?;
                node.value = Some(Value::Float32(f32::from_le_bytes(bytes)));
                node
            }
            TYPE_POINTER | TYPE_COLOR => {
                let mut node = KeyValue::node(child_name);
                let bytes: [u8; 4] = reader.read_bytes(4)?.try_into().ok()?;
                node.value = Some(Value::UInt32(u32::from_le_bytes(bytes)));
                node
            }
            TYPE_UINT64 => {
                let mut node = KeyValue::node(child_name);
                let bytes: [u8; 8] = reader.read_bytes(8)?.try_into().ok()?;
                node.value = Some(Value::UInt64(u64::from_le_bytes(bytes)));
                node
            }
            // WideString was never supported by the C# reader either.
            _ => return None,
        };

        // A truncated document must fail loudly instead of yielding zeroed nodes.
        if reader.pos >= reader.data.len() {
            return None;
        }

        object.children.push(child);
    }
    Some(object)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_name(buffer: &mut Vec<u8>, value: &str) {
        buffer.extend_from_slice(value.as_bytes());
        buffer.push(0);
    }

    fn write_string(buffer: &mut Vec<u8>, name: &str, value: &str) {
        buffer.push(TYPE_STRING);
        write_name(buffer, name);
        write_name(buffer, value);
    }

    fn write_integer(buffer: &mut Vec<u8>, name: &str, value: i32) {
        buffer.push(TYPE_INT32);
        write_name(buffer, name);
        buffer.extend_from_slice(&value.to_le_bytes());
    }

    fn write_float(buffer: &mut Vec<u8>, name: &str, value: f32) {
        buffer.push(TYPE_FLOAT32);
        write_name(buffer, name);
        buffer.extend_from_slice(&value.to_le_bytes());
    }

    fn begin_object(buffer: &mut Vec<u8>, name: &str) {
        buffer.push(TYPE_NONE);
        write_name(buffer, name);
    }

    fn end_object(buffer: &mut Vec<u8>) {
        buffer.push(TYPE_END);
    }

    fn read(data: &[u8]) -> KeyValue {
        KeyValue::parse(data).expect("document should parse")
    }

    #[test]
    fn parses_nested_schema_like_data() {
        let mut buffer = Vec::new();
        write_string(&mut buffer, "name", "ACH_ONE");
        begin_object(&mut buffer, "display");
        write_string(&mut buffer, "name", "First blood");
        write_string(&mut buffer, "desc", "Kill something.");
        end_object(&mut buffer);
        write_integer(&mut buffer, "increment", 42);
        write_float(&mut buffer, "threshold", 0.5);
        end_object(&mut buffer);

        let kv = read(&buffer);

        assert_eq!(kv["name"].as_string(""), "ACH_ONE");
        assert_eq!(kv["display"]["name"].as_string(""), "First blood");
        assert_eq!(kv["display"]["desc"].as_string(""), "Kill something.");
        assert_eq!(kv["increment"].as_integer(0), 42);
        assert_eq!(kv["threshold"].as_float(0.0), 0.5);
    }

    #[test]
    fn indexer_is_case_insensitive() {
        let mut buffer = Vec::new();
        write_string(&mut buffer, "DisplayName", "Something");
        end_object(&mut buffer);

        let kv = read(&buffer);

        assert_eq!(kv["displayname"].as_string(""), "Something");
        assert_eq!(kv["DISPLAYNAME"].as_string(""), "Something");
    }

    #[test]
    fn indexer_returns_invalid_node_for_missing_key() {
        let mut buffer = Vec::new();
        write_string(&mut buffer, "name", "ACH_ONE");
        end_object(&mut buffer);

        let kv = read(&buffer);
        let missing = &kv["does_not_exist"];

        assert!(!missing.valid);
        assert_eq!(missing.as_string("fallback"), "fallback");
        assert_eq!(missing.as_integer(-1), -1);
        assert_eq!(missing.as_float(1.5), 1.5);
        assert!(missing.as_boolean(true));
    }

    #[test]
    fn indexer_returns_invalid_node_when_there_are_no_children() {
        let kv = KeyValue::invalid();
        assert!(!kv["anything"].valid);

        let mut buffer = Vec::new();
        write_string(&mut buffer, "name", "leaf");
        end_object(&mut buffer);
        let leaf = &read(&buffer)["name"];
        assert!(!leaf["child"].valid);
    }

    #[test]
    fn indexer_returns_first_of_duplicate_keys() {
        let mut buffer = Vec::new();
        write_string(&mut buffer, "name", "first");
        write_string(&mut buffer, "name", "second");
        end_object(&mut buffer);

        let kv = read(&buffer);

        assert_eq!(kv["name"].as_string(""), "first");
    }

    #[test]
    fn as_boolean_parses_string_values() {
        for (raw, expected) in [("1", true), ("0", false), ("2", true), ("-3", true)] {
            let mut buffer = Vec::new();
            write_string(&mut buffer, "flag", raw);
            end_object(&mut buffer);
            let kv = read(&buffer);
            assert_eq!(kv["flag"].as_boolean(false), expected);
        }
    }

    #[test]
    fn as_boolean_falls_back_for_non_numeric_string() {
        let mut buffer = Vec::new();
        write_string(&mut buffer, "flag", "yes");
        end_object(&mut buffer);

        let kv = read(&buffer);

        assert!(kv["flag"].as_boolean(true));
    }

    #[test]
    fn as_integer_converts_float_nodes() {
        let mut buffer = Vec::new();
        write_float(&mut buffer, "value", 4.75);
        end_object(&mut buffer);

        let kv = read(&buffer);

        assert_eq!(kv["value"].as_integer(-1), 4);
        assert_eq!(kv["value"].as_float(-1.0), 4.75);
    }

    #[test]
    fn rejects_truncated_data() {
        let mut buffer = Vec::new();
        write_string(&mut buffer, "name", "ACH_ONE");
        // No End marker: the reader runs off the end of the stream.
        assert!(KeyValue::parse(&buffer).is_none());
    }

    #[test]
    fn rejects_string_truncated_before_its_terminator() {
        let mut buffer = Vec::new();
        buffer.push(TYPE_STRING);
        buffer.extend_from_slice(b"nam");
        assert!(KeyValue::parse(&buffer).is_none());
    }

    #[test]
    fn rejects_value_truncated_mid_integer() {
        let mut buffer = Vec::new();
        buffer.push(TYPE_INT32);
        write_name(&mut buffer, "count");
        buffer.extend_from_slice(&[1, 2, 3]);
        assert!(KeyValue::parse(&buffer).is_none());
    }

    #[test]
    fn rejects_unknown_type() {
        assert!(KeyValue::parse(&[99, 0]).is_none());
    }

    #[test]
    fn rejects_wide_string_type() {
        let mut buffer = Vec::new();
        buffer.push(TYPE_WIDESTRING);
        write_name(&mut buffer, "name");
        write_name(&mut buffer, "wide");
        end_object(&mut buffer);
        assert!(KeyValue::parse(&buffer).is_none());
    }

    #[test]
    fn rejects_trailing_bytes_after_the_root() {
        let mut buffer = Vec::new();
        write_string(&mut buffer, "name", "ACH_ONE");
        end_object(&mut buffer);
        buffer.push(0);
        assert!(KeyValue::parse(&buffer).is_none());
    }

    #[test]
    fn load_returns_none_for_missing_file() {
        let path =
            std::env::temp_dir().join(format!("sam-tests-missing-{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&path);
        assert!(KeyValue::load(&path).is_none());
    }

    #[test]
    fn load_reads_a_written_file() {
        let path = std::env::temp_dir().join(format!(
            "sam-tests-{}-{:?}.bin",
            std::process::id(),
            std::thread::current().id()
        ));
        let mut buffer = Vec::new();
        write_string(&mut buffer, "name", "ACH_ONE");
        write_integer(&mut buffer, "count", 7);
        end_object(&mut buffer);
        std::fs::write(&path, &buffer).unwrap();

        let kv = KeyValue::load(&path);
        let _ = std::fs::remove_file(&path);

        let kv = kv.expect("file should load");
        assert_eq!(kv["name"].as_string(""), "ACH_ONE");
        assert_eq!(kv["count"].as_integer(0), 7);
    }
}

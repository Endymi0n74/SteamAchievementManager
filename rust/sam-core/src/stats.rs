//! Runtime statistic values and the schema constraints enforced on edits.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum StatError {
    /// The stat is protected (permission bit 2) and cannot be changed.
    Protected,
    /// The value breaks a constraint declared in the schema.
    Constraint(String),
    /// The text is not a number.
    Invalid,
}

impl fmt::Display for StatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StatError::Protected => f.write_str("Stat is protected! -- you can't modify it"),
            StatError::Constraint(message) => f.write_str(message),
            StatError::Invalid => f.write_str("Invalid value"),
        }
    }
}

fn extra_flags(increment_only: bool, average_rate: bool, permission: i32) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if increment_only {
        parts.push("IncrementOnly");
    }
    if (permission & 2) != 0 {
        parts.push("Protected");
    }
    if (permission & !2) != 0 {
        parts.push("UnknownPermission");
    }
    if average_rate {
        parts.push("AverageRate");
    }
    if parts.is_empty() {
        "None".to_string()
    } else {
        parts.join(", ")
    }
}

/// Accepts both the dot and the comma as decimal separator so a French or
/// German keyboard layout does not get rejected as "Invalid value".
fn parse_float_text(text: &str) -> Option<f32> {
    let text = text.trim();
    if text.contains(',') && !text.contains('.') {
        text.replace(',', ".").parse().ok()
    } else {
        text.parse().ok()
    }
}

#[derive(Debug, Clone)]
pub struct IntStat {
    pub id: String,
    pub display_name: String,
    pub original: i32,
    pub value: i32,
    pub min: i32,
    pub max: i32,
    pub max_change: Option<i32>,
    pub increment_only: bool,
    pub average_rate: bool,
    pub permission: i32,
}

impl IntStat {
    pub fn set(&mut self, proposed: i32) -> Result<(), StatError> {
        if (self.permission & 2) != 0 && self.value != proposed {
            return Err(StatError::Protected);
        }
        if self.increment_only && proposed < self.value {
            return Err(StatError::Constraint(format!(
                "increment only: the value can only go up (currently {})",
                self.value
            )));
        }
        if proposed < self.min || proposed > self.max {
            return Err(StatError::Constraint(format!(
                "outside the allowed range {}..{}",
                self.min, self.max
            )));
        }
        if let Some(max_change) = self.max_change {
            if ((proposed as i64) - (self.value as i64)).abs() > max_change as i64 {
                return Err(StatError::Constraint(format!(
                    "the schema allows changing by at most {max_change} at a time"
                )));
            }
        }
        self.value = proposed;
        Ok(())
    }

    pub fn set_text(&mut self, text: &str) -> Result<(), StatError> {
        let proposed: i32 = text.trim().parse().map_err(|_| StatError::Invalid)?;
        self.set(proposed)
    }

    pub fn is_modified(&self) -> bool {
        self.value != self.original
    }

    pub fn value_text(&self) -> String {
        self.value.to_string()
    }

    pub fn extra(&self) -> String {
        extra_flags(self.increment_only, self.average_rate, self.permission)
    }

    pub fn describe_constraints(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.increment_only {
            parts.push("increment only".to_string());
        }
        if self.min != i32::MIN || self.max != i32::MAX {
            parts.push(format!("range {}..{}", self.min, self.max));
        }
        if let Some(max_change) = self.max_change {
            parts.push(format!("max change {max_change}"));
        }
        parts.join(", ")
    }
}

#[derive(Debug, Clone)]
pub struct FloatStat {
    pub id: String,
    pub display_name: String,
    pub original: f32,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub max_change: Option<f32>,
    pub increment_only: bool,
    pub average_rate: bool,
    pub permission: i32,
}

impl FloatStat {
    pub fn set(&mut self, proposed: f32) -> Result<(), StatError> {
        if (self.permission & 2) != 0 && self.value != proposed {
            return Err(StatError::Protected);
        }
        if self.increment_only && proposed < self.value {
            return Err(StatError::Constraint(format!(
                "increment only: the value can only go up (currently {})",
                self.value
            )));
        }
        if proposed < self.min || proposed > self.max {
            return Err(StatError::Constraint(format!(
                "outside the allowed range {}..{}",
                self.min, self.max
            )));
        }
        if let Some(max_change) = self.max_change {
            if ((proposed as f64) - (self.value as f64)).abs() > max_change as f64 {
                return Err(StatError::Constraint(format!(
                    "the schema allows changing by at most {max_change} at a time"
                )));
            }
        }
        self.value = proposed;
        Ok(())
    }

    pub fn set_text(&mut self, text: &str) -> Result<(), StatError> {
        let proposed = parse_float_text(text).ok_or(StatError::Invalid)?;
        self.set(proposed)
    }

    pub fn is_modified(&self) -> bool {
        self.value != self.original
    }

    pub fn value_text(&self) -> String {
        format!("{}", self.value)
    }

    pub fn extra(&self) -> String {
        extra_flags(self.increment_only, self.average_rate, self.permission)
    }

    pub fn describe_constraints(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.increment_only {
            parts.push("increment only".to_string());
        }
        if self.min != f32::MIN || self.max != f32::MAX {
            parts.push(format!("range {}..{}", self.min, self.max));
        }
        if let Some(max_change) = self.max_change {
            parts.push(format!("max change {max_change}"));
        }
        parts.join(", ")
    }
}

/// One row of the statistics tab: either an integer or a float stat.
#[derive(Debug, Clone)]
pub enum Stat {
    Int(IntStat),
    Float(FloatStat),
}

impl Stat {
    pub fn id(&self) -> &str {
        match self {
            Stat::Int(stat) => &stat.id,
            Stat::Float(stat) => &stat.id,
        }
    }

    pub fn display_name(&self) -> &str {
        match self {
            Stat::Int(stat) => &stat.display_name,
            Stat::Float(stat) => &stat.display_name,
        }
    }

    pub fn is_modified(&self) -> bool {
        match self {
            Stat::Int(stat) => stat.is_modified(),
            Stat::Float(stat) => stat.is_modified(),
        }
    }

    pub fn value_text(&self) -> String {
        match self {
            Stat::Int(stat) => stat.value_text(),
            Stat::Float(stat) => stat.value_text(),
        }
    }

    pub fn extra(&self) -> String {
        match self {
            Stat::Int(stat) => stat.extra(),
            Stat::Float(stat) => stat.extra(),
        }
    }

    pub fn describe_constraints(&self) -> String {
        match self {
            Stat::Int(stat) => stat.describe_constraints(),
            Stat::Float(stat) => stat.describe_constraints(),
        }
    }

    pub fn describe_constraints_suffix(&self) -> String {
        let constraints = self.describe_constraints();
        if constraints.is_empty() {
            String::new()
        } else {
            format!(" [{constraints}]")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_int(
        value: i32,
        increment_only: bool,
        min: i32,
        max: i32,
        max_change: Option<i32>,
        permission: i32,
    ) -> IntStat {
        IntStat {
            id: "TEST_STAT".to_string(),
            display_name: "Test stat".to_string(),
            original: value,
            value,
            min,
            max,
            max_change,
            increment_only,
            average_rate: false,
            permission,
        }
    }

    fn make_float(value: f32, min: f32, max: f32) -> FloatStat {
        FloatStat {
            id: "TEST_FLOAT".to_string(),
            display_name: "Test float".to_string(),
            original: value,
            value,
            min,
            max,
            max_change: None,
            increment_only: false,
            average_rate: false,
            permission: 0,
        }
    }

    #[test]
    fn int_accepts_numbers_and_strings() {
        let mut stat = make_int(10, false, i32::MIN, i32::MAX, None, 0);
        stat.set(42).unwrap();
        assert_eq!(stat.value, 42);
        assert!(stat.is_modified());

        stat.set_text("7").unwrap();
        assert_eq!(stat.value, 7);
    }

    #[test]
    fn int_rejects_garbage() {
        let mut stat = make_int(10, false, i32::MIN, i32::MAX, None, 0);
        assert_eq!(stat.set_text("not a number"), Err(StatError::Invalid));
        assert_eq!(stat.value, 10);
    }

    #[test]
    fn increment_only_rejects_decrease() {
        let mut stat = make_int(10, true, 0, 100, None, 0);
        let error = stat.set_text("5").unwrap_err();
        assert!(
            matches!(&error, StatError::Constraint(message) if message.contains("increment only"))
        );
        assert_eq!(stat.value, 10);
    }

    #[test]
    fn increment_only_allows_increase() {
        let mut stat = make_int(10, true, 0, 100, None, 0);
        stat.set_text("11").unwrap();
        assert_eq!(stat.value, 11);
    }

    #[test]
    fn range_rejects_values_outside() {
        let mut stat = make_int(10, false, 0, 100, None, 0);
        let error = stat.set_text("-1").unwrap_err();
        assert!(matches!(&error, StatError::Constraint(message) if message.contains("0..100")));
        assert_eq!(stat.value, 10);
        assert!(stat.set_text("101").is_err());
        assert_eq!(stat.value, 10);
    }

    #[test]
    fn max_change_limits_the_delta() {
        let mut stat = make_int(10, false, i32::MIN, i32::MAX, Some(3), 0);
        let error = stat.set_text("20").unwrap_err();
        assert!(matches!(&error, StatError::Constraint(message) if message.contains("at most 3")));
        assert_eq!(stat.value, 10);

        stat.set_text("12").unwrap();
        assert_eq!(stat.value, 12);
    }

    #[test]
    fn max_change_does_not_overflow_on_extreme_values() {
        let mut stat = make_int(i32::MIN, false, i32::MIN, i32::MAX, Some(10), 0);
        assert!(stat.set(i32::MAX).is_err());
        assert_eq!(stat.value, i32::MIN);
    }

    #[test]
    fn protected_rejects_change_but_allows_same_value() {
        let mut stat = make_int(10, false, i32::MIN, i32::MAX, None, 2);
        assert_eq!(stat.set_text("11"), Err(StatError::Protected));
        assert_eq!(stat.value, 10);

        stat.set_text("10").unwrap();
        assert_eq!(stat.value, 10);
        assert!(!stat.is_modified());
    }

    #[test]
    fn extra_reports_flags() {
        let mut stat = make_int(10, true, i32::MIN, i32::MAX, None, 0);
        assert_eq!(stat.extra(), "IncrementOnly");
        stat.average_rate = true;
        assert_eq!(stat.extra(), "IncrementOnly, AverageRate");
        assert_eq!(
            make_int(10, false, i32::MIN, i32::MAX, None, 2).extra(),
            "Protected"
        );
        assert_eq!(
            make_int(10, false, i32::MIN, i32::MAX, None, 0).extra(),
            "None"
        );
    }

    #[test]
    fn describe_constraints_lists_known_constraints() {
        let stat = make_int(10, false, i32::MIN, i32::MAX, None, 0);
        assert_eq!(stat.describe_constraints(), "");

        let stat = make_int(10, true, 0, 100, Some(5), 0);
        let description = stat.describe_constraints();
        assert!(description.contains("increment only"));
        assert!(description.contains("range 0..100"));
        assert!(description.contains("max change 5"));
    }

    #[test]
    fn constraint_suffix_is_wrapped() {
        let stat = Stat::Int(make_int(10, false, i32::MIN, i32::MAX, None, 0));
        assert_eq!(stat.describe_constraints_suffix(), "");

        let stat = Stat::Int(make_int(10, true, 0, 100, None, 0));
        let suffix = stat.describe_constraints_suffix();
        assert!(suffix.starts_with(" ["));
        assert!(suffix.ends_with(']'));
        assert!(suffix.contains("increment only"));
    }

    #[test]
    fn float_accepts_dot_and_comma() {
        let mut stat = make_float(1.5, 0.0, 10.0);
        stat.set_text("2.5").unwrap();
        assert_eq!(stat.value, 2.5);
        assert!(stat.is_modified());

        stat.set_text("3,25").unwrap();
        assert_eq!(stat.value, 3.25);
    }

    #[test]
    fn float_range_is_enforced() {
        let mut stat = make_float(1.5, 0.0, 10.0);
        let error = stat.set_text("11").unwrap_err();
        assert!(matches!(&error, StatError::Constraint(message) if message.contains("0..10")));
        assert_eq!(stat.value, 1.5);
    }
}

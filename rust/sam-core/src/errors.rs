//! User-facing messages for the EResult codes Steam sends back.

/// Translates the EResult values reported through UserStatsReceived (1101) and
/// UserStatsStored (1102) into something actionable.
pub fn translate_error(id: i32) -> String {
    match id {
        1 => "ok".to_string(),
        2 => "generic failure -- this usually means you don't own the game".to_string(),
        3 => "no connection -- Steam is offline or unreachable".to_string(),
        5 => "logged out".to_string(),
        6 => "invalid account information".to_string(),
        15 => "timed out".to_string(),
        17 => "account not found".to_string(),
        19 => "Steam service unavailable".to_string(),
        20 => "not logged on to Steam".to_string(),
        other => format!("error {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_codes_are_human_readable() {
        let cases = [
            (1, "ok"),
            (
                2,
                "generic failure -- this usually means you don't own the game",
            ),
            (3, "no connection -- Steam is offline or unreachable"),
            (5, "logged out"),
            (6, "invalid account information"),
            (15, "timed out"),
            (17, "account not found"),
            (19, "Steam service unavailable"),
            (20, "not logged on to Steam"),
        ];
        for (id, expected) in cases {
            assert_eq!(translate_error(id), expected);
        }
    }

    #[test]
    fn unknown_codes_fall_back_to_the_number() {
        for id in [-1, 14, 99] {
            let message = translate_error(id);
            assert!(message.starts_with("error "));
            assert!(message.contains(&id.to_string()));
        }
    }

    #[test]
    fn never_returns_an_empty_message() {
        for id in -5..=40 {
            assert!(!translate_error(id).trim().is_empty());
        }
    }
}

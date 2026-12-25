//! Parser for the public game list (`https://gib.me/sam/games.xml`).

/// Extracts `(app id, type)` pairs from a `<games><game type="...">id</game></games>`
/// document. A missing or empty `type` attribute becomes "normal".
pub fn parse_games_xml(xml: &str) -> Vec<(u32, String)> {
    let mut games = Vec::new();
    let mut rest = xml;

    while let Some(position) = rest.find("<game") {
        let after_name = &rest[position + "<game".len()..];
        // Skip the <games> root element and anything that is not <game ...>.
        match after_name.as_bytes().first() {
            Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n') => {}
            _ => {
                rest = after_name;
                continue;
            }
        }

        let Some(open_end) = after_name.find('>') else {
            break;
        };
        let attributes = &after_name[..open_end];
        let content_start = open_end + 1;
        let self_closing = attributes.trim_end().ends_with('/');
        let (body, next) = match after_name[content_start..].find("</game>") {
            Some(close) => (
                &after_name[content_start..content_start + close],
                content_start + close + "</game>".len(),
            ),
            None => (&after_name[content_start..], after_name.len()),
        };

        if !self_closing {
            let game_type = extract_attribute(attributes, "type")
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| "normal".to_string());
            if let Ok(id) = body.trim().parse::<u32>() {
                games.push((id, game_type));
            }
        }

        rest = &after_name[next..];
    }

    games
}

fn extract_attribute(attributes: &str, name: &str) -> Option<String> {
    let bytes = attributes.as_bytes();
    let mut index = 0;
    while let Some(offset) = attributes[index..].find(name) {
        let start = index + offset;
        let before_ok = start == 0 || bytes[start - 1].is_ascii_whitespace();
        let after = start + name.len();
        if before_ok && bytes.get(after) == Some(&b'=') {
            let value_part = attributes[after + 1..].trim_start();
            let quote = value_part.chars().next()?;
            if quote == '"' || quote == '\'' {
                let rest = &value_part[1..];
                let end = rest.find(quote)?;
                return Some(rest[..end].to_string());
            }
            let end = value_part
                .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                .unwrap_or(value_part.len());
            return Some(value_part[..end].to_string());
        }
        index = start + name.len();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_games_with_types() {
        let xml = r#"<?xml version="1.0"?>
<games>
  <game type="normal">480</game>
  <game type="demo">1234</game>
  <game>5678</game>
  <game type="mod" >91011</game>
  <game type="junk">42</game>
</games>"#;
        assert_eq!(
            parse_games_xml(xml),
            vec![
                (480, "normal".to_string()),
                (1234, "demo".to_string()),
                (5678, "normal".to_string()),
                (91011, "mod".to_string()),
                (42, "junk".to_string()),
            ]
        );
    }

    #[test]
    fn ignores_root_and_broken_entries() {
        let xml =
            "<games><game type=\"normal\">not-a-number</game><game type='demo'>7</game></games>";
        assert_eq!(parse_games_xml(xml), vec![(7, "demo".to_string())]);
        assert!(parse_games_xml("<games></games>").is_empty());
        assert!(parse_games_xml("").is_empty());
    }
}

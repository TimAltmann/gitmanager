use crate::config::ConfigSelector;
use crate::text::xml_escape;
use std::path::{Path, PathBuf};

/// Lesen und Schreiben verwenden dasselbe Attribut. Der Parser liefert
/// neben dem dekodierten Wert auch die genaue Position im Original.
fn find_add_attribute<'a, 'input>(
    doc: &'a roxmltree::Document<'input>,
    selector: &ConfigSelector,
) -> Option<roxmltree::Attribute<'a, 'input>> {
    doc.descendants()
        .filter(|node| {
            node.tag_name().name() == "add"
                && node.attribute(selector.key_attribute.as_str()) == Some(selector.key.as_str())
        })
        .find_map(|node| node.attribute_node(selector.value_attribute.as_str()))
}

fn is_invalid_file_path(file_path: &str) -> bool {
    let p = Path::new(file_path);
    if p.is_absolute() {
        return true;
    }
    // Check for ".." component on both Unix and Windows separators
    if file_path.split('/').any(|c| c == "..") || file_path.split('\\').any(|c| c == "..") {
        return true;
    }
    false
}

fn load_file(repo_path: &Path, selector: &ConfigSelector) -> Result<(PathBuf, String), String> {
    if is_invalid_file_path(&selector.file_path) {
        return Err(format!(
            "Ungültiger Dateipfad: '{}' darf nicht absolut sein oder .. enthalten",
            selector.file_path
        ));
    }
    let file_path = repo_path.join(&selector.file_path);
    let content = std::fs::read_to_string(&file_path)
        .map_err(|e| format!("Konnte {} nicht lesen: {}", file_path.display(), e))?;
    Ok((file_path, content))
}

fn parse_xml<'a>(path: &Path, content: &'a str) -> Result<roxmltree::Document<'a>, String> {
    roxmltree::Document::parse(content)
        .map_err(|e| format!("XML ungültig in {}: {}", path.display(), e))
}

pub fn read_xml_value(
    repo_path: &Path,
    selector: &ConfigSelector,
) -> Result<Option<String>, String> {
    let (path, content) = load_file(repo_path, selector)?;
    let doc = parse_xml(&path, &content)?;
    Ok(find_add_attribute(&doc, selector).map(|attr| attr.value().to_owned()))
}

pub fn write_xml_value(
    repo_path: &Path,
    selector: &ConfigSelector,
    new_value: &str,
) -> Result<(), String> {
    let (file_path, mut content) = load_file(repo_path, selector)?;
    let attr = {
        let doc = parse_xml(&file_path, &content)?;
        find_add_attribute(&doc, selector)
            .ok_or_else(|| {
                format!(
                    "Key '{}' nicht gefunden in {}",
                    selector.key, selector.file_path
                )
            })?
            .range()
    };
    // range_value() kürzt Abstände um das Gleichheitszeichen auf 255 Bytes.
    // Im vollständigen Attribut begrenzen erstes und letztes Anführungszeichen den Wert.
    let quote = content[attr.clone()]
        .find(['\'', '"'])
        .ok_or_else(|| format!("Ungültiges Attribut in {}", selector.file_path))?;
    content.replace_range(attr.start + quote + 1..attr.end - 1, &xml_escape(new_value));
    crate::config::write_atomic(&file_path, content.as_bytes())
        .map_err(|e| format!("Konnte {} nicht speichern: {e:#}", file_path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    /// Ein auskommentierter Eintrag mit demselben Key bleibt unberührt;
    /// geändert wird die wirksame Zeile.
    #[test]
    fn replace_value_skips_commented_out_entries() {
        let xml = concat!(
            "<appSettings>\n",
            "  <!-- <add key=\"Database\" value=\"prod\"/> -->\n",
            "  <add key=\"Database\" value=\"dev\"/>\n",
            "</appSettings>"
        );
        let dir = tempdir().unwrap();
        let path = dir.path().join("App.config");
        let sel = make_selector("Database");
        fs::write(&path, xml).unwrap();
        write_xml_value(dir.path(), &sel, "test").unwrap();
        let out = fs::read_to_string(&path).unwrap();
        assert!(out.contains("<!-- <add key=\"Database\" value=\"prod\"/> -->"));
        assert!(out.contains("<add key=\"Database\" value=\"test\"/>"));
        // Nur im Kommentar vorhanden: nichts zu ändern
        let only_comment = "<a><!-- <add key=\"K\" value=\"v\"/> --></a>";
        fs::write(&path, only_comment).unwrap();
        assert!(write_xml_value(dir.path(), &make_selector("K"), "x").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), only_comment);
    }

    fn make_selector(key: &str) -> ConfigSelector {
        ConfigSelector {
            id: "db".into(),
            display_name: "DB".into(),
            file_path: "App.config".into(),
            key: key.into(),
            key_attribute: "key".into(),
            value_attribute: "value".into(),
            kind: crate::config::XmlSelectorKind::AddKeyValue,
            options: vec![],
            allow_custom: false,
        }
    }

    #[test]
    fn xml_write_leaves_unrelated_tmp_file_untouched() {
        let dir = tempdir().unwrap();
        let tmp = dir.path().join("App.config.tmp");
        fs::write(&tmp, "unrelated").unwrap();
        fs::write(
            dir.path().join("App.config"),
            r#"<add key="DB" value="dev"/>"#,
        )
        .unwrap();
        write_xml_value(dir.path(), &make_selector("DB"), "prod").unwrap();
        assert_eq!(fs::read_to_string(tmp).unwrap(), "unrelated");
    }

    #[test]
    fn read_add_key_value_found() {
        let xml = r#"<?xml version="1.0"?><configuration><appSettings><add key="Database" value="dev" /></appSettings></configuration>"#;
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("App.config"), xml).unwrap();
        assert_eq!(
            read_xml_value(dir.path(), &make_selector("Database")).unwrap(),
            Some("dev".into())
        );
    }
    #[test]
    fn read_not_found_returns_none() {
        let xml = r#"<configuration><appSettings><add key="Other" value="x"/></appSettings></configuration>"#;
        let dir = tempdir().unwrap();
        fs::write(dir.path().join("App.config"), xml).unwrap();
        assert_eq!(
            read_xml_value(dir.path(), &make_selector("Database")).unwrap(),
            None
        );
    }
    #[test]
    fn write_targets_the_same_attribute_as_read() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("App.config");
        let sel = make_selector("DB");
        for prefix in [
            r#"<app><![CDATA[<add key="DB" value="old"/>]]><add key="DB""#,
            r#"<app><add key="DB" note='use value="old"'"#,
            r#"<app><add key="D&#66;" note="a > b""#,
        ] {
            fs::write(&path, format!("{prefix} value = 'dev'/></app>")).unwrap();
            assert_eq!(
                read_xml_value(dir.path(), &sel).unwrap().as_deref(),
                Some("dev")
            );
            write_xml_value(dir.path(), &sel, "A&B's").unwrap();
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                format!("{prefix} value = 'A&amp;B&apos;s'/></app>")
            );
        }
    }

    #[test]
    fn write_preserves_long_attribute_spacing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("App.config");
        let prefix = format!("<add key='DB' value{}=", " ".repeat(256));
        fs::write(&path, format!("{prefix}'dev'/>")).unwrap();
        write_xml_value(dir.path(), &make_selector("DB"), "prod").unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            format!("{prefix}'prod'/>")
        );
    }

    #[test]
    fn write_preserves_comments_and_whitespace() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("App.config");
        fs::write(
            &path,
            "<!-- comment -->\n<configuration>\n  <appSettings>\n    <add key=\"Database\" value=\"dev\" />\n  </appSettings>\n</configuration>",
        )
        .unwrap();
        let sel = make_selector("Database");
        write_xml_value(dir.path(), &sel, "prod").unwrap();
        let out = fs::read_to_string(&path).unwrap();
        assert!(out.contains("<!-- comment -->"));
        assert!(out.contains(r#"value="prod""#));
    }
}

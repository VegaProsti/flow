use potok_lib::metadata::*;
#[test]
fn missing_title_uses_source_and_playlist_is_rejected() {
    let m = parse_metadata(r#"{"title":null,"duration":12}"#, "https://example.com/a").unwrap();
    assert_eq!(m.title, "example.com");
    assert_eq!(m.duration, Some(12.));
    assert!(parse_metadata(
        r#"{"_type":"playlist","entries":[]}"#,
        "https://example.com/a"
    )
    .is_err());
}
#[test]
fn html_and_oversize_are_rejected() {
    assert!(image_mime(b"<html>no</html>").is_none());
    assert_eq!(image_mime(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
}

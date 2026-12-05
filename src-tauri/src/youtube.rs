use crate::model::AppResult;
use std::{
    io::{Read, Write},
    path::Path,
};

pub fn is_youtube(url: &str) -> bool {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .is_some_and(|h| {
            h == "youtu.be"
                || h == "youtube.com"
                || h.ends_with(".youtube.com")
                || h == "youtube-nocookie.com"
                || h.ends_with(".youtube-nocookie.com")
        })
}

/// Copy only YouTube cookies to a disposable jar. yt-dlp may rewrite this jar,
/// but must never modify the user's export or load unrelated browser cookies.
pub fn cookie_jar(source: Option<&Path>, url: &str) -> AppResult<Option<tempfile::NamedTempFile>> {
    if !is_youtube(url) {
        return Ok(None);
    }
    let Some(source) = source else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    std::fs::File::open(source)
        .map_err(|_| "Файл cookies YouTube недоступен. Выберите его заново в настройках.")?
        .take(2 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Не удалось прочитать cookies YouTube.")?;
    if bytes.len() > 2 * 1024 * 1024 {
        return Err("Файл cookies слишком большой.".into());
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| "Нужен текстовый файл cookies в формате Netscape.")?;
    let text = text.trim_start_matches('\u{feff}');
    if !text.starts_with("# Netscape HTTP Cookie File") && !text.starts_with("# HTTP Cookie File") {
        return Err("Нужен файл cookies.txt в формате Netscape.".into());
    }
    let mut selected = String::from("# Netscape HTTP Cookie File\n");
    let mut count = 0;
    for line in text.lines() {
        if line.is_empty() || (line.starts_with('#') && !line.starts_with("#HttpOnly_")) {
            continue;
        }
        let columns: Vec<_> = line.split('\t').collect();
        if columns.len() != 7 {
            return Err("Некорректная строка в файле cookies.".into());
        }
        let domain = columns[0]
            .trim_start_matches("#HttpOnly_")
            .trim_start_matches('.')
            .to_ascii_lowercase();
        if domain != "youtube.com" && !domain.ends_with(".youtube.com") {
            continue;
        }
        if !["TRUE", "FALSE"].contains(&columns[1])
            || !["TRUE", "FALSE"].contains(&columns[3])
            || columns[4].parse::<u64>().is_err()
        {
            return Err("Некорректный формат cookies YouTube.".into());
        }
        selected.push_str(line);
        selected.push('\n');
        count += 1;
    }
    if count == 0 {
        return Err("В этом файле нет cookies youtube.com.".into());
    }
    let mut jar =
        tempfile::NamedTempFile::new().map_err(|_| "Не удалось подготовить cookies YouTube.")?;
    jar.write_all(selected.as_bytes())
        .map_err(|_| "Не удалось подготовить cookies YouTube.")?;
    Ok(Some(jar))
}

pub fn add_cookie_arg(args: &mut Vec<String>, jar: &Option<tempfile::NamedTempFile>) {
    if let Some(jar) = jar {
        args.extend([
            "--cookies".into(),
            jar.path().to_string_lossy().into_owned(),
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cookies_are_scoped_and_original_is_never_modified() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cookies.txt");
        let original = "# Netscape HTTP Cookie File\n#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tsynthetic\n.example.com\tTRUE\t/\tFALSE\t0\tother\tprivate\n";
        std::fs::write(&path, original).unwrap();
        assert!(
            cookie_jar(Some(&path), "https://youtube.com.evil.example/a")
                .unwrap()
                .is_none()
        );
        assert!(cookie_jar(Some(&path), "https://www.tiktok.com/a")
            .unwrap()
            .is_none());
        let jar = cookie_jar(Some(&path), "https://youtu.be/test")
            .unwrap()
            .unwrap();
        let content = std::fs::read_to_string(jar.path()).unwrap();
        assert!(content.contains("#HttpOnly_.youtube.com"));
        assert!(!content.contains("private"));
        std::fs::write(jar.path(), "changed").unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);
    }
    #[test]
    fn invalid_cookie_files_are_actionable_without_exposing_content() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cookies.txt");
        std::fs::write(&path, "secret-not-a-cookie-file").unwrap();
        let error = cookie_jar(Some(&path), "https://youtube.com/watch?v=test").unwrap_err();
        assert!(error.contains("Netscape"));
        assert!(!error.contains("secret"));
    }
}

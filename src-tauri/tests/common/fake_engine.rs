use std::{io::Write, time::Duration};
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|s| s == "--dump-single-json") {
        if args.last().unwrap().contains("download-without-preview") {
            if args.iter().any(|s| s == "--extractor-retries") {
                std::thread::sleep(Duration::from_secs(2));
                eprintln!("ERROR: preview unavailable");
                std::process::exit(1);
            }
            println!(r#"{{"_type":"video","id":"download-without-preview","title":"Test"}}"#);
            return;
        }
        if args.last().unwrap().contains("slow-close") {
            std::thread::sleep(Duration::from_secs(30));
        }
        if args.last().unwrap().contains("playlist-only") {
            println!("{{\"_type\":\"playlist\",\"entries\":[{{\"id\":\"a\"}},{{\"id\":\"b\"}}]}}");
        } else {
            println!("{{\"_type\":\"video\",\"id\":\"a\",\"title\":\"Test\"}}");
        }
        return;
    }
    if let Some(info) = args.windows(2).find(|a| a[0] == "--load-info-json") {
        if std::fs::read_to_string(&info[1]).is_ok_and(|s| s.contains("download-without-preview")) {
            let template = args.windows(2).find(|a| a[0] == "-o").unwrap();
            let folder = std::path::Path::new(&template[1]).parent().unwrap();
            std::fs::create_dir_all(folder).unwrap();
            let file = folder.join("without-preview.mp4");
            std::fs::write(&file, b"fixture media").unwrap();
            println!("POTOK_FILE {}", json_string(&file.to_string_lossy()));
            return;
        }
    }
    match args.get(1).map(String::as_str) {
        Some("tree") => {
            let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
            cmd.args(["child", &args[2]]);
            let mut c = cmd.spawn().unwrap();
            println!("CHILD {}", c.id());
            std::io::stdout().flush().unwrap();
            let _ = c.wait();
        }
        Some("child") => loop {
            std::fs::write(&args[2], format!("{:?}", std::time::SystemTime::now())).unwrap();
            std::thread::sleep(Duration::from_millis(30));
        },
        Some("fail") => {
            eprintln!("ERROR failure");
            std::process::exit(1)
        }
        _ => println!("POTOK_FILE \"C:\\\\Videos\\\\test.mp4\""),
    }
}

fn json_string(value: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' | '\\' => { out.push('\\'); out.push(c); }
            '\u{0000}'..='\u{001f}' => { write!(out, "\\u{:04x}", c as u32).unwrap(); }
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}
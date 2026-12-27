// Offline stdio fixture. Never opens sockets or reads credentials.
use std::{
    fs,
    io::{self, BufRead, Write},
    path::PathBuf,
    time::Duration,
};

fn main() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--test-descendant") {
        std::thread::sleep(Duration::from_secs(30));
        return;
    }
    assert!(args.any(|arg| arg == "cli_auth_credentials_store=\"keyring\""));
    assert!(std::env::var_os("OPENAI_API_KEY").is_none());
    assert!(std::env::var_os("CODEX_API_KEY").is_none());
    let home = PathBuf::from(std::env::var_os("CODEX_HOME").unwrap());
    assert_eq!(home, std::env::current_dir().unwrap());
    let event = |name: &str| {
        if let Some(parent) = home.parent() {
            if let Ok(mut file) = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(parent.join("events.fixture"))
            {
                let _ = writeln!(file, "{name}");
            }
        }
    };
    // 模式来源：账户目录内的 mode.fixture，其次是上级目录（应用运行时账户目录随机生成，
    // 无法预先写入），都没有时回退到 a。`auto` 按目录名派生，保证同一轮里不同账户读到不同读数。
    let mode = fs::read_to_string(home.join("mode.fixture"))
        .or_else(|_| fs::read_to_string(home.parent().unwrap().join("mode.fixture")))
        .map(|text| text.trim().to_string())
        .unwrap_or_else(|_| "a".to_string());
    let mode = if mode == "auto" {
        let even = home
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.as_bytes().first().copied())
            .is_some_and(|byte| byte % 2 == 0);
        if even { "a".to_string() } else { "b".to_string() }
    } else {
        mode
    };
    fs::write(home.join("pid.fixture"), std::process::id().to_string()).unwrap();
    event("spawn");
    if home.join("spawn-child.fixture").exists() {
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--test-descendant")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        fs::write(home.join("child.fixture"), child.id().to_string()).unwrap();
    }
    let mut id = 0;
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        if !line.contains("\"id\":") {
            continue;
        }
        id += 1;
        if line.contains("\"initialize\"") {
            if home.join("hang-init.fixture").exists() {
                fs::write(home.join("blocked.fixture"), b"").unwrap();
                std::thread::sleep(Duration::from_secs(60));
            }
            event("initialize");
            println!(r#"{{"id":{id},"result":{{}}}}"#);
        } else if line.contains("account/login/start") {
            assert!(line.contains("\"type\":\"chatgpt\""));
            if mode == "crash" {
                return;
            }
            if mode == "cancel" {
                let child = std::process::Command::new(std::env::current_exe().unwrap())
                    .arg("--test-descendant")
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .unwrap();
                fs::write(home.join("child.fixture"), child.id().to_string()).unwrap();
            }
            println!(
                r#"{{"id":{id},"result":{{"type":"chatgpt","loginId":"mock","authUrl":"https://auth.openai.com/oauth/authorize?state=synthetic"}}}}"#
            );
            println!(r#"{{"method":"account/login/completed","params":{{"success":true}}}}"#);
            println!(
                r#"{{"method":"account/login/completed","params":{{"loginId":"different","success":true}}}}"#
            );
            if mode == "a" || mode == "b" {
                fs::write(home.join("authenticated.fixture"), b"").unwrap();
                println!(
                    r#"{{"method":"account/login/completed","params":{{"loginId":"mock","success":true}}}}"#
                );
            }
        } else if line.contains("account/login/cancel") {
            assert!(line.contains("\"loginId\":\"mock\""));
            println!(
                r#"{{"method":"account/login/completed","params":{{"loginId":"mock","success":true}}}}"#
            );
        } else if line.contains("account/read") {
            assert!(line.contains("\"refreshToken\":false"));
            if home.join("crash.fixture").exists() {
                return;
            }
            if home.join("authenticated.fixture").exists() {
                let owner = fs::read_to_string(home.join("owner.fixture"))
                    .ok()
                    .map(|text| text.trim().to_string())
                    .filter(|text| !text.is_empty())
                    .unwrap_or_else(|| format!("{mode}@example.invalid"));
                event("owner");
                println!(
                    r#"{{"id":{id},"result":{{"account":{{"type":"chatgpt","email":"{owner}"}}}}}}"#
                );
            } else {
                println!(r#"{{"id":{id},"result":{{"account":null}}}}"#);
            }
        } else if line.contains("account/rateLimits/read") {
            if home.join("crash.fixture").exists() {
                return;
            }
            if home.join("hang.fixture").exists() {
                fs::write(home.join("blocked.fixture"), b"").unwrap();
                std::thread::sleep(Duration::from_secs(60));
            }
            let used = if mode == "a" { 27 } else { 35 };
            event("limits");
            println!(
                r#"{{"id":{id},"result":{{"rateLimits":{{"primary":{{"windowDurationMins":300,"usedPercent":{used},"resetsAt":1790931230}},"secondary":{{"windowDurationMins":10080,"usedPercent":39,"resetsAt":1791064657}}}}}}}}"#
            );
        } else {
            panic!("unsupported fixture method");
        }
    }
}

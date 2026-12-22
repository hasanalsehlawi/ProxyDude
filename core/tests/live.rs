//! Real-network check, run by hand: cargo test --test live -- --ignored --nocapture
use proxydude_core::{Engine, rules::Rules};
use std::{process::Command, time::Duration};

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn repeat_real_https() {
    let dir = std::env::temp_dir().join(format!("proxydude-live-{}", std::process::id()));
    let engine = Engine::start(&dir, 0, vec![]).await.unwrap();
    engine.set_rules(Rules { ssl_hosts: vec!["example.com".into()], ..Rules::default() }).unwrap();
    let proxy = format!("http://127.0.0.1:{}", engine.port());
    let out = Command::new("/usr/bin/curl")
        .args(["-s", "-o", "/dev/null", "-w", "%{http_code}", "-x", &proxy, "--cacert"])
        .arg(dir.join("ca.pem"))
        .args(["--compressed", "-H", "Accept: text/html", "https://example.com/"])
        .output()
        .unwrap();
    println!("curl: {}", String::from_utf8_lossy(&out.stdout));
    tokio::time::sleep(Duration::from_millis(500)).await;
    for f in engine.list("") {
        println!("{} {} {} {} {}", f["id"], f["method"], f["url"], f["state"], f["status"]);
    }
    let id = engine.list("example.com").iter().find(|f| f["method"] == "GET").unwrap()["id"].as_u64().unwrap();
    println!("headers: {:?}", engine.detail(id).unwrap()["reqHeaders"]);
    engine.repeat(id).await.unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    for f in engine.list("") {
        println!("{} {} {} {} {} {}", f["id"], f["method"], f["url"], f["state"], f["status"], f["error"]);
    }
    let hdrs = vec![("Connection".to_string(), "keep-alive".to_string()), ("Keep-Alive".into(), "timeout=5".into()), ("Upgrade-Insecure-Requests".into(), "1".into()), ("Accept-Encoding".into(), "gzip, deflate, br, zstd".into()), ("Cookie".into(), "a=b".into()), ("Origin".into(), "https://example.com".into())];
    let again = engine.compose("GET", "https://example.com/", hdrs, String::new()).await;
    println!("compose: {again:?}");
    tokio::time::sleep(Duration::from_secs(3)).await;
    for f in engine.list("") {
        println!("{} {} {} {} {} {}", f["id"], f["method"], f["url"], f["state"], f["status"], f["error"]);
    }
}

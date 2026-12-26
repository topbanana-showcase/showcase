//! Looking for a new version and downloading it, against a small server on this
//! PC: what is taken, what is refused, and what is asked for. The "installer"
//! is a line of text signed with a throwaway key, and nothing is installed.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use finals_core::updates::{fetch, plugin};
use serde_json::{Value, json};

const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEVFOUQyQjFGNTU4QTg5QzYKUldUR2lZcFZIeXVkN3JSKzBJdVViSkZnSEhnbmVIVnp2ZzZLOTIvaUtKVUUxMUZxM2FyaTZvd1EK";
const INSTALLER: &[u8] = b"MZ this is not a program, only a file to sign\n";
/// Signed as version 0.3.1.
const SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVUR2lZcFZIeXVkN29UazhlOUJWKy93endZK0RGa2RsemJVSVlWOXUvWHJBT0N6cVp3ekh3Q0pHRlZ1Y1dZdGswSEt5THdGZ092TzdRT1hGYjFVZk0zcnc3UWtVaDRvMGcwPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4MDc0NjUzCWZpbGU6cHJldGVuZF8wLjMuMV94NjQtc2V0dXAuZXhlCXZlcnNpb246MC4zLjEKQlB3eDlaYU9memRIeFZMVXptZXVRcjdxa2JibG9jcytvcUl4eEczR0sybjVuOEFQb25vTEQ0ZXpTMVBkeEd1elZKS1ZKdEhEbDBvSmNkNTk1Tk0rQkE9PQo=";

struct Server {
    port: u16,
    asked: Arc<Mutex<Vec<String>>>,
}

/// `latest` is given the server's own address.
fn serve(latest: impl Fn(&str) -> Value, installer: &'static [u8]) -> Server {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let latest = latest(&format!("http://127.0.0.1:{port}")).to_string();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let seen = asked.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut lines = BufReader::new(&s).lines().map_while(Result::ok).take_while(|l| !l.is_empty());
            let first = lines.next().unwrap_or_default();
            let rest: Vec<String> = lines.collect();
            let body = if first.contains("latest.json") { latest.as_bytes() } else { installer };
            seen.lock().unwrap().push(format!("{first}\n{}", rest.join("\n")));
            let _ = write!(&s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = (&s).write_all(body);
        }
    });
    Server { port, asked }
}

fn release(version: &str, url: &str) -> Value {
    json!({ "version": version, "notes": "", "pub_date": "2026-12-23T12:00:00Z", "platforms": { "windows-x86_64": { "signature": SIGNATURE, "url": url } } })
}

/// Version 0.3.0 looks: the version it got, or why it didn't.
fn look(updater: Value, skip: Option<&str>) -> Result<Option<String>, String> {
    let mut ctx = tauri::test::mock_context(tauri::test::noop_assets());
    ctx.package_info_mut().version = "0.3.0".parse().unwrap();
    ctx.config_mut().plugins.0.insert("updater".into(), updater);
    let app = tauri::test::mock_builder().plugin(plugin()).build(ctx).unwrap();
    tauri::async_runtime::block_on(fetch(app.handle(), skip)).map(|g| g.map(|g| g.version)).map_err(|e| format!("{e:#}"))
}

/// As in tauri.conf.json, but for the server on this PC.
fn conf(s: &Server) -> Value {
    json!({ "endpoints": [format!("http://127.0.0.1:{}/x/latest.json", s.port)], "pubkey": PUBKEY, "requireSignedVersion": true, "dangerousInsecureTransportProtocol": true })
}

#[test]
fn a_newer_version_is_downloaded() {
    let s = serve(|at| release("0.3.1", &format!("{at}/x/app.exe")), INSTALLER);
    assert_eq!(look(conf(&s), None), Ok(Some("0.3.1".into())));
    let asked = s.asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert!(asked[0].starts_with("GET /x/latest.json HTTP/1.1") && asked[1].starts_with("GET /x/app.exe HTTP/1.1"), "{asked:?}");
    // Nothing about the player or this PC goes along.
    for line in asked.iter().flat_map(|a| a.lines().skip(1)) {
        let name = line.split(':').next().unwrap().to_ascii_lowercase();
        assert!(["accept", "user-agent", "host", "accept-encoding"].contains(&name.as_str()), "{line}");
    }
}

#[test]
fn the_same_version_or_one_to_skip_is_not_downloaded() {
    for (version, skip) in [("0.3.0", None), ("0.2.9", None), ("0.3.1", Some("0.3.1"))] {
        let s = serve(|at| release(version, &format!("{at}/x/app.exe")), INSTALLER);
        assert_eq!(look(conf(&s), skip), Ok(None), "{version}");
        assert_eq!(s.asked.lock().unwrap().len(), 1);
    }
}

#[test]
fn an_installer_that_isnt_ours_is_refused() {
    let s = serve(|at| release("0.3.1", &format!("{at}/x/app.exe")), b"MZ something else");
    assert!(look(conf(&s), None).is_err(), "its bytes were changed");
    // An older installer of ours offered as a newer one.
    let s = serve(|at| release("0.3.2", &format!("{at}/x/app.exe")), INSTALLER);
    let why = look(conf(&s), None).unwrap_err();
    assert!(why.contains("signed for version 0.3.1"), "{why}");
}

#[test]
fn an_installer_on_another_server_is_not_even_asked_for() {
    let other = serve(|_| json!({}), INSTALLER);
    let url = format!("http://127.0.0.1:{}/x/app.exe", other.port);
    let s = serve(|_| release("0.3.1", &url), INSTALLER);
    assert!(look(conf(&s), None).unwrap_err().contains("another server"));
    assert!(other.asked.lock().unwrap().is_empty());
}

#[test]
fn without_an_address_or_a_key_nothing_is_asked() {
    let s = serve(|at| release("0.3.1", &format!("{at}/x/app.exe")), INSTALLER);
    let mut no_key = conf(&s);
    no_key["pubkey"] = "".into();
    assert!(look(no_key, None).is_err());
    assert!(look(json!({ "endpoints": [], "pubkey": "" }), None).is_err());
    assert!(s.asked.lock().unwrap().is_empty());
}

/// The private address must not end up in the log, which players may send on.
#[test]
fn a_failure_doesnt_say_the_address() {
    let gone = json!({ "endpoints": ["http://127.0.0.1:1/secret/latest.json"], "pubkey": PUBKEY, "dangerousInsecureTransportProtocol": true });
    let why = look(gone, None).unwrap_err();
    assert!(!why.contains("secret"), "{why}");
}

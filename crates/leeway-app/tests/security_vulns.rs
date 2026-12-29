//! The Security workbench's vulnerability database: the panel's Update now reads NVD's feeds, GitHub's advisories,
//! CISA's known exploited list and ExploitDB's index (served here by a local stand-in). The UI retains the same
//! shared catalog API, and agent sessions discover the CLI skill instead of separate vulnerability tools.
#![allow(clippy::unwrap_used)]

use leeway_app::{Backend, BaseRegistry, PluginInfo, Sink};
use leeway_core::plugin::Plugin;
use leeway_core::provider::Provider;
use leeway_core::testing::{reply, ScriptedProvider};
use leeway_workbench_security::vulndb as db;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NVD: &str = r#"{"vulnerabilities":[
  {"cve":{"id":"CVE-2020-11023","published":"2020-04-29T21:15:11.743","vulnStatus":"Analyzed",
    "descriptions":[{"lang":"en","value":"In jQuery versions greater than or equal to 1.0.3 and before 3.5.0, passing HTML containing option elements from untrusted sources to one of jQuery's DOM manipulation methods may execute untrusted code."}],
    "metrics":{"cvssMetricV31":[{"type":"Primary","cvssData":{"baseScore":6.9,"baseSeverity":"MEDIUM","vectorString":"CVSS:3.1/AV:N"}}]},
    "configurations":[{"nodes":[{"cpeMatch":[{"vulnerable":true,"criteria":"cpe:2.3:a:jquery:jquery:*:*:*:*:*:*:*:*","versionStartIncluding":"1.0.3","versionEndExcluding":"3.5.0"}]}]}],
    "references":[{"url":"https://blog.jquery.com/2020/04/10/jquery-3-5-0-released/","tags":["Vendor Advisory"]}]}}
]}"#;
const KEV: &str = r#"{"vulnerabilities":[{"cveID":"CVE-2020-11023","vendorProject":"JQuery","product":"JQuery","vulnerabilityName":"JQuery Cross-Site Scripting (XSS) Vulnerability","dateAdded":"2025-01-23","knownRansomwareCampaignUse":"Unknown"}]}"#;
const GITHUB: &str = r#"[{"ghsa_id":"GHSA-jpcq-cgw6-v4j6","cve_id":"CVE-2020-11023","html_url":"https://github.com/advisories/GHSA-jpcq-cgw6-v4j6",
  "summary":"Potential XSS vulnerability in jQuery","description":"Passing HTML containing option elements to jQuery's DOM manipulation methods may execute untrusted code.",
  "severity":"medium","published_at":"2020-04-29T22:18:55Z","updated_at":"2023-11-01T00:00:00Z","withdrawn_at":null,"references":[],
  "vulnerabilities":[{"package":{"ecosystem":"npm","name":"jquery"},"vulnerable_version_range":">= 1.0.3, < 3.5.0","first_patched_version":"3.5.0"}]}]"#;
const EDB: &str = "id,file,description,date_published,author,type,platform,port,date_added,date_updated,verified,codes\n49766,exploits/javascript/webapps/49766.txt,\"jQuery 1.0.3 - Cross-Site Scripting (XSS)\",2021-04-13,x,webapps,javascript,,2021-04-13,2021-04-13,0,CVE-2020-11023\n";

fn gz(text: &str) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
    e.write_all(text.as_bytes()).unwrap();
    e.finish().unwrap()
}

/// Serves the feeds: NVD's 2020 file holds the entry, every other year is empty.
fn feeds() -> (String, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let seen = Arc::new(Mutex::new(vec![]));
    let s = seen.clone();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap() == 0 || h == "\r\n" {
                    break;
                }
            }
            let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
            s.lock().unwrap().push(path.clone());
            let body = if path.ends_with("nvdcve-2.0-2020.json.gz") {
                gz(NVD)
            } else if path.ends_with(".json.gz") {
                gz(r#"{"vulnerabilities":[]}"#)
            } else if path.starts_with("/advisories") {
                GITHUB.as_bytes().to_vec()
            } else if path.ends_with("kev.json") {
                KEV.as_bytes().to_vec()
            } else {
                EDB.as_bytes().to_vec()
            };
            let mut c = c;
            let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = c.write_all(&body);
        }
    });
    (base, seen)
}

fn until(rx: &mpsc::Receiver<Value>, kind: &str) {
    loop {
        let ev = rx.recv_timeout(Duration::from_secs(30)).expect("events");
        if ev["kind"] == kind {
            return;
        }
    }
}

fn no_plugins() -> Vec<Box<dyn Plugin>> {
    vec![]
}

#[test]
fn update_now_fills_the_database_and_the_agent_looks_up_and_adds_to_it() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::env::set_var("LEEWAY_HOME", &home);
    std::env::set_var("LEEWAY_VAULT_KEY", "11".repeat(32));
    let (base, seen) = feeds();
    std::env::set_var("LEEWAY_NVD_FEEDS_URL", format!("{base}/nvd"));
    std::env::set_var("LEEWAY_GITHUB_ADVISORIES_URL", format!("{base}/advisories"));
    std::env::set_var("LEEWAY_KEV_URL", format!("{base}/kev.json"));
    std::env::set_var("LEEWAY_EXPLOITDB_URL", format!("{base}/files_exploits.csv"));
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.json"), r#"{"provider":"scripted","model":"m","undo_files":false}"#).unwrap();
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();

    let model = ScriptedProvider::new(vec![reply("Done."), reply("\"Lookup\"")]);
    let m = model.clone();
    let base_reg = leeway_app::standard_registry(no_plugins);
    let registry: BaseRegistry = Arc::new(move |config, cwd, purpose| {
        let mut r = base_reg(config, cwd, purpose)?;
        let m = m.clone();
        r.add_provider(
            "scripted",
            Arc::new(move |_: &leeway_core::Config| Ok(Box::new(m.clone()) as Box<dyn Provider>)),
        );
        Ok(r)
    });
    let (tx, rx) = mpsc::channel::<Value>();
    let tx = Mutex::new(tx);
    let sink: Sink = Arc::new(move |v| {
        let _ = tx.lock().unwrap().send(v);
    });
    let b = Backend::new(registry, vec![PluginInfo { name: "none".into(), description: String::new() }], sink);
    let call = |cmd: &str, args: Value| b.call(cmd, args);
    let sec = |action: &str, args: Value| b.call("security", json!({"action": action, "args": args}));

    call("install_workbench", json!({"name": "security"})).unwrap();
    let skill = std::fs::read_to_string(home.join("workbenches/security/skills/vulnerabilities/SKILL.md")).unwrap();
    assert!(skill.contains("security-catalog search"));
    assert!(skill.contains("security-catalog update"));
    assert!(!skill.contains("security-catalog edit"));
    assert!(!skill.contains("security-catalog add"));

    // Empty at first; Update now reads the feeds in the background.
    let s = sec("vulns_status", json!({})).unwrap();
    assert_eq!(s["empty"], true);
    assert_eq!(s["status"]["running"], false);
    assert_eq!(sec("vulns_update", json!({})).unwrap()["status"]["running"], true);
    let t = Instant::now();
    let s = loop {
        let s = sec("vulns_status", json!({})).unwrap();
        if s["status"]["running"] == false {
            break s;
        }
        assert!(t.elapsed() < Duration::from_secs(60), "the update didn't finish: {s}");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert_eq!(s["empty"], false);
    let sources: Vec<(String, u64, String)> = s["status"]["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            (
                x["name"].as_str().unwrap().to_string(),
                x["count"].as_u64().unwrap(),
                x["error"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect();
    assert_eq!(
        sources,
        [
            ("nvd".into(), 1, String::new()),
            ("kev".into(), 1, String::new()),
            ("exploitdb".into(), 1, String::new()),
            ("github".into(), 1, String::new())
        ]
    );
    assert_eq!(s["products"], json!([{"key": "jquery:jquery", "count": 1}]));
    assert!(seen.lock().unwrap().iter().any(|p| p == "/nvd/nvdcve-2.0-2002.json.gz"));

    // The agent receives the CLI skill and no obsolete model-facing catalog tools.
    let p = call(
        "create_project",
        json!({"name": "Northwind", "workdir": {"kind": "local", "path": work}, "workbench": "security"}),
    )
    .unwrap();
    let project = p["id"].as_str().unwrap().to_string();
    call("new_session", json!({"workdir": "", "project": project})).unwrap();
    let wbs = call("session_workbenches", json!({})).unwrap();
    assert!(wbs[0]["panels"].as_array().unwrap().iter().any(|p| p["id"] == "vulns" && p["view"] == "vulns"), "{wbs}");
    call("set_permission", json!({"mode": "bypass"})).unwrap();
    call("send_message", json!({"text": "What's known about jQuery 3.4.1?"})).unwrap();
    until(&rx, "turn_end");
    let instructions = std::fs::read_to_string(home.join("workbenches/security/INSTRUCTIONS.md")).unwrap();
    assert!(instructions.contains("security-catalog search"));
    assert!(wbs[0]["skills"].as_array().unwrap().iter().any(|s| s == "vulnerabilities"));
    let offered = wbs[0]["tools"].as_array().unwrap();
    assert!(offered.iter().all(|t| !t.as_str().unwrap_or("").starts_with("vuln_")), "{offered:?}");
    assert!(offered.iter().any(|t| t == "report_write"));

    // The CLI uses these same public APIs (its binary entry point is covered by leeway-cli integration tests).
    let q = db::Query { query: "jquery 3.4.1".into(), limit: 20, ..Default::default() };
    let found = db::search(&home, &q).unwrap();
    assert_eq!(found.total, 1);
    assert!(found.entries[0].line().contains("CVE-2020-11023"));
    let change: db::Change = serde_json::from_value(json!({
        "id": "CVE-2020-11023",
        "exploits": [{"source": "metasploit", "id": "auxiliary/scanner/http/jquery_placeholder"}],
        "notes": "On the marketing pages."
    }))
    .unwrap();
    let entry = db::write(&home, change, "fixture-chat", false).unwrap();
    assert_eq!(entry.notes, "On the marketing pages.");
    let invalid: db::Change = serde_json::from_value(json!({
        "title": "Synthetic entry", "notes": "```not metadata```",
        "affected": [{"product": "widget"}]
    }))
    .unwrap();
    assert!(db::write(&home, invalid, "fixture-chat", true).unwrap_err().contains("never exploit code"));

    // The panel shows the entry with the agent's change, and the person can add their own.
    let f = sec("vulns_search", json!({"query": "jquery", "version": "3.4.1"})).unwrap();
    assert_eq!(f["total"], 1);
    let v = &f["entries"][0];
    assert_eq!(v["known_exploited"]["added"], "2025-01-23");
    assert_eq!(v["fixed"], json!(["3.5.0"]));
    assert_eq!(v["affected"][0]["versions"], "1.0.3 to before 3.5.0");
    assert_eq!(v["exploits"][0]["url"], "https://www.exploit-db.com/exploits/49766");
    assert_eq!(v["exploits"][1]["label"], "auxiliary/scanner/http/jquery_placeholder");
    assert_eq!(v["notes"], "On the marketing pages.");
    assert_eq!(v["nvd"], "https://nvd.nist.gov/vuln/detail/CVE-2020-11023");
    assert_eq!(v["ghsa"], json!(["GHSA-jpcq-cgw6-v4j6"]));
    assert_eq!(v["references"][0]["url"], "https://github.com/advisories/GHSA-jpcq-cgw6-v4j6");
    assert_eq!(v["affected"][1]["name"], "jquery (npm)");
    assert_eq!(sec("vuln_get", json!({"id": "ghsa-jpcq-cgw6-v4j6"})).unwrap()["id"], "CVE-2020-11023");
    let mine = sec("vuln_write", json!({"add": true, "change": {"title": "Default admin password", "severity": "high", "affected": [{"product": "Acme router", "end": "4.2", "end_excl": true}]}})).unwrap();
    assert_eq!(mine["id"], "V-0001");
    assert_eq!(mine["by"], "you");
    assert_eq!(sec("vuln_get", json!({"id": "V-0001"})).unwrap()["affected"][0]["fixed_in"], "4.2");
}

//! Read-only cloud MQTT watcher: subscribes to device/<serial>/report on the Bambu cloud broker
//! (username u_<uid>, password = account token), requests pushall, and logs job-relevant changes
//! and every non-push_status message (e.g. the cloud-dispatched project_file echo) with secrets
//! redacted. Sends nothing else.
//!   cargo run -p bambu-net --example cloud_watch -- <serial> <seconds> <log.jsonl>
use std::io::Write;
use std::time::Duration;
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS, TlsConfiguration, Transport};

fn redact(s: &str) -> String {
    let mut v: serde_json::Value = match serde_json::from_str(s) { Ok(v) => v, Err(_) => return s.chars().take(2000).collect() };
    fn walk(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => for (k, x) in m.iter_mut() {
                let kl = k.to_ascii_lowercase();
                if ["url_enc", "param_enc", "sign_string", "passwd", "authkey", "ttcode", "ttcode_enc", "access_code", "password"].contains(&kl.as_str()) {
                    if let Some(s) = x.as_str() { *x = serde_json::json!(format!("<redacted {} chars>", s.len())); }
                } else if kl == "url" {
                    if let Some(s) = x.as_str() { *x = serde_json::json!(s.split('?').next().unwrap_or("").to_string() + if s.contains('?') { "?<query redacted>" } else { "" }); }
                } else { walk(x) }
            },
            serde_json::Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    walk(&mut v);
    v.to_string()
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let (serial, secs, out) = (args[1].clone(), args[2].parse::<u64>()?, &args[3]);
    let mut cloud = bambu_net::cloud::Cloud::load_saved().ok_or_else(|| anyhow::anyhow!("no session"))?;
    let uid = cloud.uid().await?;
    let host = cloud.endpoints().mqtt_host.clone();
    let mut o = MqttOptions::new(format!("bambu-net-watch-{}", std::process::id()), host, 8883);
    o.set_credentials(format!("u_{uid}"), cloud.access_token().to_string());
    o.set_keep_alive(Duration::from_secs(30));
    o.set_max_packet_size(1 << 22, 1 << 22);
    o.set_transport(Transport::Tls(TlsConfiguration::Rustls(bambu_net::tls::public_client_config())));
    let (c, mut ev) = AsyncClient::new(o, 10);
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(out)?;
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    let mut last = String::new();
    loop {
        let Ok(r) = tokio::time::timeout_at(end, ev.poll()).await else { break };
        match r {
            Ok(Event::Incoming(Packet::ConnAck(a))) => {
                eprintln!("connected {:?}", a.code);
                c.subscribe(format!("device/{serial}/report"), QoS::AtMostOnce).await?;
                c.publish(format!("device/{serial}/request"), QoS::AtMostOnce, false,
                    r#"{"pushing":{"command":"pushall","push_target":1,"sequence_id":"20000","version":1}}"#).await?;
            }
            Ok(Event::Incoming(Packet::Publish(p))) => {
                let s = String::from_utf8_lossy(&p.payload).to_string();
                let v: serde_json::Value = serde_json::from_str(&s).unwrap_or_default();
                let now = chrono::Local::now().format("%H:%M:%S");
                if v.pointer("/print/command").and_then(|x| x.as_str()) == Some("push_status") {
                    let pr = &v["print"];
                    let key = format!("state={} stg_cur={} pct={} layer={} sub={} err={} file={} subtask={} task={} nozzle_t={}/{} bed_t={}/{}",
                        pr["gcode_state"], pr["stg_cur"], pr["mc_percent"], pr["layer_num"], pr["mc_print_sub_stage"], pr["print_error"],
                        pr["gcode_file"], pr["subtask_name"], pr["task_id"], pr["nozzle_temper"], pr["nozzle_target_temper"], pr["bed_temper"], pr["bed_target_temper"]);
                    let short = key.split(" nozzle_t").next().unwrap_or("").to_string();
                    if short != last && (pr.get("gcode_state").is_some() || pr.get("stg_cur").is_some() || pr.get("print_error").is_some()) {
                        eprintln!("{now} {key}");
                        last = short;
                    }
                    if pr.get("hms").is_some() { eprintln!("{now} hms={}", pr["hms"]); }
                } else {
                    let r = redact(&s);
                    eprintln!("{now} MSG {}", r.chars().take(1500).collect::<String>());
                    writeln!(f, "{now} {r}")?;
                }
            }
            Ok(_) => {}
            Err(e) => { eprintln!("mqtt error: {e}"); tokio::time::sleep(Duration::from_secs(2)).await; }
        }
    }
    Ok(())
}

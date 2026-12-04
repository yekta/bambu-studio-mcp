// Scratch: read-only LAN MQTT dump (subscribe + pushall + get_version).
use std::time::Duration;
use rumqttc::{AsyncClient, Event, MqttOptions, Packet, QoS, TlsConfiguration, Transport};
#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (ip, serial, secs, out) = (&args[1], &args[2], args[3].parse::<u64>().unwrap(), &args[4]);
    let code = bambu_net::local_config::access_code(serial).expect("no access code");
    let mut o = MqttOptions::new(format!("bas-dump-{}", std::process::id()), ip.as_str(), 8883);
    o.set_credentials("bblp", code);
    o.set_keep_alive(Duration::from_secs(30));
    o.set_max_packet_size(1 << 22, 1 << 22);
    o.set_transport(Transport::Tls(TlsConfiguration::Rustls(bambu_net::tls::printer_client_config(
        bambu_net::tls::PrinterTrust::Serial(serial.clone())))));
    let (c, mut ev) = AsyncClient::new(o, 10);
    let mut f = std::fs::File::create(out).unwrap();
    use std::io::Write;
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let r = tokio::time::timeout_at(end, ev.poll()).await;
        let Ok(r) = r else { break };
        match r {
            Ok(Event::Incoming(Packet::ConnAck(a))) => {
                eprintln!("connack {:?}", a);
                c.subscribe(format!("device/{serial}/report"), QoS::AtMostOnce).await.unwrap();
                c.publish(format!("device/{serial}/request"), QoS::AtMostOnce, false,
                    r#"{"pushing":{"sequence_id":"0","command":"pushall","version":1,"push_target":1}}"#).await.unwrap();
                c.publish(format!("device/{serial}/request"), QoS::AtMostOnce, false,
                    r#"{"info":{"sequence_id":"1","command":"get_version"}}"#).await.unwrap();
                // Optional extra READ-ONLY query (allow-listed).
                if let Some(extra) = args.get(5) {
                    let ok = extra.contains("\"app_cert_list\"") || extra.contains("\"get_version\"") || extra.contains("\"pushall\"") || extra.contains("\"extrusion_cali_get\"");
                    assert!(ok && (!extra.contains("\"print\"") || extra.contains("\"extrusion_cali_get\"")), "only read-only queries allowed");
                    c.publish(format!("device/{serial}/request"), QoS::AtMostOnce, false, extra.clone()).await.unwrap();
                }
            }
            Ok(Event::Incoming(Packet::Publish(p))) => {
                writeln!(f, "{}", String::from_utf8_lossy(&p.payload)).unwrap();
                eprintln!("msg {} bytes", p.payload.len());
            }
            Ok(e) => eprintln!("{e:?}"),
            Err(e) => { eprintln!("err {e}"); tokio::time::sleep(Duration::from_secs(2)).await; }
        }
    }
}

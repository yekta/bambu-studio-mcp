//! Native cloud print dispatch test (POST /v1/user-service/my/task without app PoP headers).
//! Limited to the user's A1 mini for an authorized start-and-cancel test; refuses if busy.
//!   cargo run -p bambu-net --example cloud_task_submit -- <file.gcode.3mf> 0300AAAAAAAAAAA
use bambu_net::cloud::Cloud;
use bambu_net::cloud_print::{CloudPrintRequest, task_body};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let (file, serial) = (&args[1], &args[2]);
    anyhow::ensure!(serial == "0300AAAAAAAAAAA", "this test is limited to the A1 mini 0300AAAAAAAAAAA");
    let cloud = Cloud::load_saved().ok_or_else(|| anyhow::anyhow!("no session"))?;
    let dev = cloud.devices().await?.into_iter().find(|d| &d.dev_id == serial).ok_or_else(|| anyhow::anyhow!("not bound"))?;
    anyhow::ensure!(dev.online && dev.print_status != "RUNNING", "printer busy/offline: {:?}", dev.print_status);
    let req: CloudPrintRequest = serde_json::from_value(serde_json::json!({
        "device_id": serial, "file": file, "title": "bambu-net native test (cancel)", "bed_type": "textured_plate",
        "use_ams": false, "timelapse": false, "bed_leveling": true
    }))?;
    let up = cloud.upload_print(&req, None).await?;
    eprintln!("uploaded project {} model {}", up.project.project_id, up.project.model_id);
    let body = task_body(&req, &up);
    eprintln!("POST /my/task (no PoP) body: {}", bambu_net::json::to_sorted_string(&body));
    match cloud.submit_task(&body, None).await {
        Ok(t) => println!("RESULT: /my/task ACCEPTED: {}", t.raw),
        Err(e) => println!("RESULT: /my/task refused: {e}"),
    }
    Ok(())
}

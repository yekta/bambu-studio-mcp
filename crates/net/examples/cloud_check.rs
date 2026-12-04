//! Read-only live check of the native cloud client with the saved session.
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut cloud = bambu_net::cloud::Cloud::load_saved().ok_or_else(|| anyhow::anyhow!("no saved session"))?;
    println!("session: {}", serde_json::to_string(&cloud.session_info())?);
    println!("uid: {}", cloud.uid().await?);
    println!("profile: {}", serde_json::to_string(&cloud.profile().await?)?);
    for d in cloud.devices().await? {
        println!("device: {} (access code {} chars)", serde_json::to_string(&d)?, d.access_code.len());
    }
    let page = cloud.tasks(&bambu_net::cloud::TaskQuery { limit: Some(3), ..Default::default() }).await?;
    println!("tasks: total {}", page.total);
    for t in &page.tasks {
        println!("  {} {:?} status={} dev={} plate={} {}g", t.id, t.title, t.status, t.device_name, t.plate_index, t.weight);
    }
    Ok(())
}

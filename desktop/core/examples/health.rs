//! Check the server the app syncs from: cargo run -p anser-core --example health
fn main() -> anyhow::Result<()> {
    let server = anser_core::cache::server_url();
    let rtt = anser_core::sync::healthz(&server)?;
    println!("{server} ok in {} ms", rtt.as_millis());
    Ok(())
}

//! `cargo run -p example-axum` (debug: templates from disk, reloaded when edited; development error page), or
//! `cargo run -p example-axum --release` (embedded templates, production error pages). `PORT` sets the port (3000).

use site::{Config, Site};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_env();
    println!("templates: {:?}, debug: {}", config.templates, config.debug);
    let site = Site::new(config)?;
    let port = std::env::var("PORT").unwrap_or_else(|_| "3000".into());
    let listener = tokio::net::TcpListener::bind(format!("127.0.0.1:{port}")).await?;
    println!("listening on http://{}", listener.local_addr()?);
    axum::serve(listener, example_axum::app(site)).await?;
    Ok(())
}

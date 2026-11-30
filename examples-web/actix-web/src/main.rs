//! `cargo run -p example-actix-web` (debug: templates from disk, reloaded when edited; development error page), or
//! `cargo run -p example-actix-web --release` (embedded templates, production error pages). `PORT` sets the port
//! (3000).

use site::{Config, Site};

#[actix_web::main]
async fn main() -> std::io::Result<()> {
    let config = Config::from_env();
    println!("templates: {:?}, debug: {}", config.templates, config.debug);
    let site = Site::new(config).map_err(std::io::Error::other)?;
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|port| port.parse().ok())
        .unwrap_or(3000);
    println!("listening on http://127.0.0.1:{port}");
    // the factory runs once per worker; every worker shares the one environment and its compiled templates
    actix_web::HttpServer::new(move || example_actix_web::app(site.clone()))
        .bind(("127.0.0.1", port))?
        .run()
        .await
}

use laravel::{Application, crypt::Encrypter, foundation::ApplicationBuilder};
use tokio::{net::TcpListener, runtime::Runtime};

use crate::{backend::TOKEN, routes};

pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .with_config(|config, _| {
            config.app.url = crate::ORIGIN.into();
            config.app.key = Some(Encrypter::generate_key(config.app.cipher));
        })
        .with_middleware(|middleware, _| {
            middleware.trust_hosts(["127.0.0.1"]);
        })
        .with_views(|views, _| {
            views.namespace("agent-webview", laravel::embed!("resources/views"));
        })
        .with_routing(|routing, _| {
            routing
                .health("/up")
                .assets("agent-webview", laravel::embed!("public"))
                .api_prefix("/api")
                .api(routes::api::routes)
                .web(routes::web::routes);
        })
}

pub fn serve(runtime: &Runtime) -> Result<(), Box<dyn std::error::Error>> {
    let mut nonce = [0u8; 24];
    getrandom::fill(&mut nonce)?;
    let token = nonce
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    assert!(TOKEN.set(token).is_ok());

    let application = configure().create();
    let listener = runtime.block_on(async {
        application
            .boot()
            .await
            .map_err(|error| error.to_string())?;
        TcpListener::bind("127.0.0.1:18771")
            .await
            .map_err(|error| error.to_string())
    })?;
    runtime.spawn(async move {
        if let Err(error) = axum::serve(listener, application.into_router()).await {
            eprintln!("Laravel Rust server: {error}");
        }
    });
    Ok(())
}

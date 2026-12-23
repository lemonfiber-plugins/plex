//! The adapter's process: read the plugin's key, then answer the core until stopped.

use std::process::ExitCode;
use std::sync::Arc;

use lemonfiber_adapter_kit::credential::Upstream;
use lemonfiber_adapter_kit::settings::{asked, Asked, Settings};
use lemonfiber_adapter_kit::web::Web;
use lemonfiber_contract::adapter::about_path;
use plex_adapter::plex::Plex;

#[tokio::main]
async fn main() -> ExitCode {
    let outcome = match asked(std::env::args().skip(1), plex_adapter::adapter::ADDRESS) {
        Ok(Asked::Serve(settings)) => serve(&settings).await,
        Ok(Asked::Health(settings)) => health(&settings).await,
        Err(why) => Err(why),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("plex-adapter: {why}");
            ExitCode::FAILURE
        }
    }
}

async fn serve(settings: &Settings) -> Result<(), String> {
    let key = lemonfiber_adapter_kit::key_in(&settings.configuration)
        .map_err(|why| format!("the plugin's key could not be read: {why}"))?;
    if key.is_empty() {
        return Err("the plugin's key is empty".to_owned());
    }
    let env = |name: &str| std::env::var(name).ok();
    let sign_ins = plex_adapter::adapter::sign_ins(
        env(plex_adapter::adapter::SIGN_INS_PER_DEVICE).as_deref(),
        env(plex_adapter::adapter::SIGN_INS_WAITING).as_deref(),
    )?;
    let web = Web::new().map_err(|why| format!("no HTTP client could be made: {why}"))?;
    let plex = Plex::new(
        Arc::new(web),
        settings.upstream.clone(),
        std::path::Path::new(plex_adapter::adapter::SHARED),
        Arc::new(Upstream::in_directory(
            &settings.configuration,
            plex_adapter::adapter::CODE,
        )),
    )
    .keeping_records_in(&settings.configuration)
    .signing_in_under(sign_ins, Arc::new(lemonfiber_random::Os));
    let plex = match env(plex_adapter::adapter::PLEX_TV_ADDRESS) {
        Some(address) => plex.asking_plex_tv_at(address),
        None => plex,
    };
    let listener = tokio::net::TcpListener::bind(&settings.listen)
        .await
        .map_err(|why| format!("{} could not be listened on: {why}", settings.listen))?;
    eprintln!("plex-adapter: answering on {}", settings.listen);
    lemonfiber_adapter_kit::serving(
        plex_adapter::adapter::kit(key, Arc::new(plex)),
        listener,
        stopped(),
    )
    .await
    .map_err(|why| format!("serving stopped: {why}"))
}

async fn health(settings: &Settings) -> Result<(), String> {
    let key = lemonfiber_adapter_kit::key_in(&settings.configuration)
        .map_err(|why| format!("the plugin's key could not be read: {why}"))?;
    let port = settings
        .listen
        .rsplit_once(':')
        .map(|(_, port)| port)
        .ok_or_else(|| format!("{} names no port", settings.listen))?;
    let answer = lemonfiber_adapter_kit::web::client_builder()
        .build()
        .map_err(|why| format!("no client could be built: {why}"))?
        .get(format!("http://127.0.0.1:{port}{}", about_path()))
        .bearer_auth(key)
        .timeout(std::time::Duration::from_secs(3))
        .send()
        .await
        .map_err(|why| format!("nothing answered: {why}"))?;
    if answer.status().is_success() {
        Ok(())
    } else {
        Err(format!("it answered {}", answer.status()))
    }
}

async fn stopped() {
    let interrupted = tokio::signal::ctrl_c();
    match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        Ok(mut terminated) => {
            tokio::select! {
                _ = interrupted => {}
                _ = terminated.recv() => {}
            }
        }
        Err(_) => {
            let _ = interrupted.await;
        }
    }
}

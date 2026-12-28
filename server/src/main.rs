use lfm::{api, backup, jobs, App, Config};
use std::net::SocketAddr;
use std::time::Duration;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("gezond") {
        // Voor de healthcheck van de container, zonder extra programma's.
        let port = std::env::var("LFM_PORT").unwrap_or_else(|_| "8080".into());
        let ok = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().unwrap().get(format!("http://127.0.0.1:{port}/health/ready")).send().await.is_ok_and(|r| r.status().is_success());
        std::process::exit(i32::from(!ok));
    }
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,sqlx=warn".into())).init();
    if let Err(e) = run(&args).await {
        tracing::error!("{e}");
        std::process::exit(1);
    }
}

async fn run(args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) == Some("meet") {
        for s in lfm::ai::eval::scores() {
            println!("{}: {}/{} bruikbaar, {} harde fouten", s.function, s.good, s.cases, s.hard);
            s.failed.iter().for_each(|f| println!("   {f}"));
        }
        return Ok(());
    }
    let cfg = Config::from_env();
    std::fs::create_dir_all(cfg.data_dir.join("config")).and_then(|_| {
        let t = cfg.data_dir.join("config/.schrijftest");
        std::fs::write(&t, "ok").and_then(|_| std::fs::remove_file(t))
    }).map_err(|e| format!("Datamap {} is niet beschrijfbaar ({e}). Controleer de eigenaar van de dataset.", cfg.data_dir.display()))?;
    let url = match std::env::var("DATABASE_URL") {
        Ok(u) if !u.is_empty() => u.parse::<sqlx::postgres::PgConnectOptions>().map_err(|_| "DATABASE_URL klopt niet".to_string())?,
        _ => {
            let v = |k: &str, d: &str| std::env::var(k).ok().filter(|s| !s.is_empty()).unwrap_or(d.into());
            let pass = match std::env::var("DB_PASSWORD_FILE").ok().filter(|s| !s.is_empty()) {
                Some(f) => std::fs::read_to_string(f).map_err(|e| format!("DB_PASSWORD_FILE: {e}"))?.trim().to_string(),
                None => v("DB_PASSWORD", ""),
            };
            sqlx::postgres::PgConnectOptions::new().host(&v("DB_HOST", "db")).port(v("DB_PORT", "5432").parse().unwrap_or(5432)).username(&v("DB_USER", "food")).database(&v("DB_NAME", "food")).password(&pass)
        }
    };
    let mut n = 0;
    let db = loop {
        match sqlx::postgres::PgPoolOptions::new().max_connections(10).acquire_timeout(Duration::from_secs(10)).connect_with(url.clone()).await {
            Ok(p) => break p,
            Err(e) if n < 30 => {
                n += 1;
                tracing::info!("wacht op database ({n}): {e}");
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            Err(e) => return Err(format!("Database niet bereikbaar: {e}")),
        }
    };
    // Neemt een databasevergrendeling: ook bij twee gelijktijdige starts loopt elke migratie één keer.
    lfm::db::MIGRATOR.run(&db).await.map_err(|e| format!("Migratie mislukt, er is niets half toegepast: {e}"))?;
    match args.first().map(String::as_str) {
        Some("herstel") => {
            let f = args.get(1).ok_or("Gebruik: herstel <bestand>")?;
            let mut d = std::fs::read(f).map_err(|e| format!("{f}: {e}"))?;
            if d.starts_with(b"LFM1") {
                d = backup::decrypt(cfg.backup_passphrase.as_deref().ok_or("LFM_BACKUP_PASSPHRASE ontbreekt")?, &d).map_err(|e| e.message)?;
            }
            let r = backup::restore(&db, &d).await.map_err(|e| e.message)?;
            println!("Hersteld: {}", r["rows"]);
            return Ok(());
        }
        Some("backup") => {
            let app = App { db, cfg: cfg.into(), http: reqwest::Client::new() };
            println!("{}", backup::run(&app, false).await.map_err(|e| e.message)?);
            return Ok(());
        }
        Some("wachtwoord") => {
            // Noodtoegang vanaf de TrueNAS-shell; vraagt nooit iets aan een externe dienst.
            let (u, p) = (args.get(1).ok_or("Gebruik: wachtwoord <gebruiker> <nieuw wachtwoord>")?, args.get(2).ok_or("Nieuw wachtwoord ontbreekt")?);
            println!("{}", api::reset_password(&db, u, p).await.map_err(|e| e.message)?);
            return Ok(());
        }
        Some(x) => return Err(format!("Onbekende opdracht '{x}'. Kies herstel, backup, meet, wachtwoord of gezond.")),
        None => {}
    }
    let app = App { db, cfg: cfg.into(), http: reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).user_agent("leon-food-manager").build().map_err(|e| e.to_string())? };
    if let Some(c) = api::setup_code(&app).await.map_err(|e| e.message)? {
        tracing::info!("Eerste installatie. Open de website en gebruik installatiecode {c}");
    }
    tokio::spawn(jobs::run(app.clone()));
    tokio::spawn(jobs::run_offers(app.clone()));
    let addr: SocketAddr = format!("0.0.0.0:{}", std::env::var("LFM_PORT").unwrap_or_else(|_| "8080".into())).parse().map_err(|_| "LFM_PORT klopt niet")?;
    let l = tokio::net::TcpListener::bind(addr).await.map_err(|e| format!("Poort {addr}: {e}"))?;
    tracing::info!("Leon Food Manager {} luistert op {addr}", env!("CARGO_PKG_VERSION"));
    let stop = async {
        let mut t = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signaal");
        tokio::select! { _ = t.recv() => {}, _ = tokio::signal::ctrl_c() => {} }
    };
    axum::serve(l, api::router(app).into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(stop).await.map_err(|e| e.to_string())
}

//! `cobalt-server` — the single binary that is cobalt
//! (`design/01_requirements.md` §7: a monolith with the database embedded).
//!
//! It boots in the order of `design/09_runtime_spec.md` §1.1, then serves the
//! Leptos application and its server functions until it is asked to stop.

// The composed shell resolves through a deeply nested future whose layout
// exceeds rustc's default query-depth limit when linked here.
#![recursion_limit = "256"]

use std::net::SocketAddr;

use axum::routing::any;
use axum::Router;
use cobalt_app::state::AppState;
use cobalt_app::{shell, App};
use cobalt_db::Db;
use leptos::prelude::*;
use leptos_axum::{generate_route_list, LeptosRoutes};
use tower_cookies::CookieManagerLayer;
use tracing::info;

mod audit;
mod auth_gate;
mod chat;
mod config;
mod files;
mod jobs;
mod mail;
mod meeting;
mod startup;

fn main() -> anyhow::Result<()> {
    // The SSR render and the embedded database are both stack-hungry; give the
    // runtime room rather than tuning individual call sites.
    let handle = std::thread::Builder::new()
        .name("cobalt-main".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_stack_size(8 * 1024 * 1024)
                .build()
                .expect("failed to build the tokio runtime")
                .block_on(run())
        })
        .expect("failed to spawn the main thread");

    handle
        .join()
        .unwrap_or_else(|_| Err(anyhow::anyhow!("main thread panicked")))
}

async fn run() -> anyhow::Result<()> {
    // Structured output on stdout, collected by the container platform. The
    // audit log is a separate channel and lives in the database
    // (`design/05_non_functional.md` §8).
    tracing_subscriber::fmt()
        // 標準エラーへ出す。標準出力はファイルへ流すとブロック単位で溜まり、
        // **落ちるまで1行も現れない**。実機確認では、原因を追いたい場面で
        // ログが空という事態を2度招いた（2026-08-27）。診断は溜めない。
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,cobalt=debug".into()),
        )
        .init();

    // 1. The environment: data directory and encryption key.
    let config = config::BootConfig::from_env()?;
    info!(data_dir = %config.data_dir.display(), "cobalt を起動します");

    // 2. Open the database. Failing here stops the process.
    let db = Db::connect(&config.data_dir)
        .await
        .map_err(|error| anyhow::anyhow!("データベースを開けません: {error}"))?;

    // 3–7. Settings, first-run construction, storage, dependencies, sweeps.
    let (storage, report) =
        startup::prepare(&db, &config.admin, config.storage_root.as_deref()).await?;
    let state = AppState::new(
        db.clone(),
        config.encryption_key.as_str(),
        storage,
        report.storage,
    );
    cobalt_app::state::install(state.clone());

    // 8. Background jobs.
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    jobs::spawn(&state, &shutdown_rx);

    // 9. Accept requests.
    cobalt_app::register_server_functions();

    let addr: SocketAddr = config.bind.parse().map_err(|error| {
        anyhow::anyhow!("待ち受けアドレスが不正です ({}): {error}", config.bind)
    })?;
    // The compiled bundle (WASM, JS, CSS) sits under the site root: `cargo
    // leptos` writes it to `target/site`, and the container image points
    // `LEPTOS_SITE_ROOT` at the copy it ships.
    let site_root = std::env::var("LEPTOS_SITE_ROOT").unwrap_or_else(|_| "target/site".to_string());
    let leptos_options = LeptosOptions::builder()
        .output_name("cobalt")
        .site_root(site_root.clone())
        .site_pkg_dir("pkg")
        .site_addr(addr)
        // 成果物の名前に内容のハッシュを入れる（`Cargo.toml` の `hash-files`）。
        //
        // 名前が版ごとに変わらないと、ブラウザは手元の写しを使い続ける。実機
        // 確認では**直した修正が届かないまま同じ不具合を3度報告させた**。
        // 対応表は実行ファイルと同じディレクトリの `hash.txt` から読まれ、
        // 無ければハッシュ無しの名前に落ちるので、単体で組んだ場合も動く。
        .hash_files(true)
        .build();
    let routes = generate_route_list(App);

    let app = Router::new()
        // Server functions are mounted explicitly: the generated route list
        // covers pages only.
        .route("/api/{*fn_name}", any(leptos_axum::handle_server_fns))
        // The bytes of the web storage travel here rather than through a
        // server function: a file can be gigabytes, and an argument cannot.
        .merge(files::router(state.clone()))
        .merge(audit::router(state.clone()))
        .merge(meeting::router(state.clone()))
        // Chat attachments and the live feed, for the same reason: a body
        // and a long-lived response are not server-function shapes.
        .merge(chat::router(state.clone()))
        // メールの添付も同じ理由でここに置く（本文はサーバ関数）。
        .merge(mail::router(state))
        .leptos_routes(&leptos_options, routes, {
            let options = leptos_options.clone();
            move || shell(options.clone())
        })
        .fallback(leptos_axum::file_and_error_handler(shell))
        .layer(axum::middleware::from_fn({
            let db = db.clone();
            move |request: axum::extract::Request, next: axum::middleware::Next| {
                let db = db.clone();
                async move { auth_gate::gate(db, request, next).await }
            }
        }))
        // 組み立てた成果物は毎回問い合わせさせる。
        //
        // `cobalt.js` と `cobalt.wasm` は版が変わっても**名前が同じ**なので、
        // 何も指定しないとブラウザは中身を確かめずに手元の写しを使う。更新した
        // のに古い版が動き続け、直したはずの不具合がそのまま出る。実際、
        // 2026-08-23 の実機確認では直後のビルドが読まれず、同じ場所で落ちる
        // ままだった（同一のアドレスがスタックに出て気づいた）。
        //
        // `no-cache` は「使うな」ではなく「使う前に確かめろ」で、変わって
        // いなければ 304 が返る。転送量はほぼ増えない。
        .layer(axum::middleware::from_fn(
            |request: axum::extract::Request, next: axum::middleware::Next| async move {
                let is_bundle = request.uri().path().starts_with("/pkg/");
                // 手元の写しがいつのものかを、返す前に控えておく。
                let held = request
                    .headers()
                    .get(axum::http::header::IF_MODIFIED_SINCE)
                    .cloned();
                let mut response = next.run(request).await;
                if !is_bundle {
                    return response;
                }
                // 名前に内容のハッシュが入っているので、同じ名前なら中身も
                // 同じである。確かめる往復すら要らない——変われば名前が変わり、
                // 別の経路になる。
                response.headers_mut().insert(
                    axum::http::header::CACHE_CONTROL,
                    axum::http::HeaderValue::from_static("public, max-age=31536000, immutable"),
                );

                // 変わっていなければ中身を送らない。`no-cache` は「確かめろ」で
                // あって「毎回送れ」ではない。これが無いと、頁を開くたびに
                // 数十MBの組み立て済みWASMが丸ごと流れる。
                //
                // 比べるのは文字列そのもの。ブラウザは受け取った
                // `Last-Modified` をそのまま返すので、日付として解釈し直す
                // 必要がなく、解釈がずれて**変わったものを変わっていないと
                // 答えてしまう**危険もない。一致しなければ普通に送る。
                let unchanged = held.is_some_and(|since| {
                    response
                        .headers()
                        .get(axum::http::header::LAST_MODIFIED)
                        .is_some_and(|stamp| *stamp == since)
                });
                if !unchanged {
                    return response;
                }
                let mut headers = std::mem::take(response.headers_mut());
                headers.remove(axum::http::header::CONTENT_LENGTH);
                let mut answer = axum::response::Response::new(axum::body::Body::empty());
                *answer.status_mut() = axum::http::StatusCode::NOT_MODIFIED;
                *answer.headers_mut() = headers;
                answer
            },
        ))
        .layer(CookieManagerLayer::new())
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(leptos_options);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    info!(%addr, site_root = %site_root.as_str(), "受付を開始しました");

    axum::serve(listener, app.into_make_service())
        .with_graceful_shutdown(async move {
            let _ = tokio::signal::ctrl_c().await;
            info!("停止要求を受け取りました");
            let _ = shutdown_tx.send(true);
        })
        .await?;

    Ok(())
}

pub mod batch;
pub mod commands;
pub mod diff;
pub mod export;
pub mod fingerprint;
pub mod image_actions;
pub mod index;
pub mod indexer;
pub mod metadata;
pub mod organize;
pub mod paths;
pub mod prompt;
pub mod protocol;
pub mod ratings;
pub mod scanner;
pub mod settings;
pub mod stats;
pub mod thumbs;
pub mod watcher;
pub mod wordcloud;

use commands::AppState;
use paths::{Mode, Paths};
use tauri::Manager;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

pub fn run() {
    let paths = Paths::resolve();
    if paths.mode == Mode::Portable {
        std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &paths.webview_data_dir);
    }
    init_logging(&paths);

    let settings = settings::load(&paths.settings_file);
    tracing::info!(
        mode = ?paths.mode,
        data_dir = %paths.data_dir.display(),
        "starting PixTrace"
    );

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::new(paths, settings))
        .invoke_handler(tauri::generate_handler![
            commands::get_app_info,
            commands::get_recent_workspaces,
            commands::remove_recent_workspace,
            commands::set_recent_workspace_pinned,
            commands::get_workspace_state,
            commands::open_workspace,
            commands::rescan_workspace,
            commands::rebuild_index,
            commands::get_cache_stats,
            commands::clear_cache,
            commands::set_cache_limit,
            commands::set_watch_enabled,
            commands::delete_images,
            commands::search_images,
            commands::list_image_ids,
            commands::get_filter_options,
            commands::list_prompt_groups,
            commands::set_rating,
            commands::clear_rating,
            commands::get_image_detail,
            commands::get_image_asset,
            commands::get_index_progress,
            commands::cancel_indexing,
            diff::get_compare_diff,
            export::export_images,
            export::export_images_target,
            export::export_metadata,
            export::cancel_export,
            image_actions::copy_text,
            image_actions::copy_image,
            image_actions::reveal_image,
            image_actions::export_contact_sheet,
            batch::get_batch_progress,
            batch::cancel_batch,
            batch::batch_set_rating,
            batch::batch_set_tags,
            batch::batch_set_favorite,
            batch::batch_add_to_album,
            batch::batch_remove_from_album,
            batch::batch_delete,
            batch::batch_move,
            batch::preview_batch_rename,
            batch::batch_rename,
            batch::undo_last_batch,
            fingerprint::start_fingerprint_scan,
            fingerprint::cancel_fingerprint_scan,
            fingerprint::get_fingerprint_progress,
            fingerprint::get_fingerprint_summary,
            fingerprint::list_exact_duplicate_groups,
            fingerprint::list_similar_duplicate_groups,
            fingerprint::list_prompt_variant_groups,
            fingerprint::find_similar_images,
            wordcloud::expand_prompt_terms,
            wordcloud::suggest_prompt_terms,
            organize::get_organize_overview,
            organize::get_image_organize,
            organize::create_tag,
            organize::update_tag,
            organize::delete_tag,
            organize::set_image_tags,
            organize::set_favorite,
            organize::create_album,
            organize::update_album,
            organize::delete_album,
            organize::add_images_to_album,
            organize::remove_images_from_album,
            organize::create_saved_query,
            organize::update_saved_query,
            organize::delete_saved_query,
            stats::get_stats_overview,
            stats::get_prompt_term_analysis,
        ])
        .register_asynchronous_uri_scheme_protocol("pixtrace", |context, request, responder| {
            let app = context.app_handle().clone();
            tauri::async_runtime::spawn(async move {
                let limiter = app.state::<AppState>().protocol_limiter.clone();
                let _permit = limiter.acquire_owned().await.ok();
                let handle = app.clone();
                let result = tauri::async_runtime::spawn_blocking(move || {
                    protocol::handle(&handle, &request)
                })
                .await;
                responder.respond(match result {
                    Ok(response) => response,
                    Err(_) => protocol::server_error(),
                });
            });
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                let state = app_handle.state::<AppState>();
                state.rating_snapshot.flush();
                state.organize_snapshots.flush();
            }
        });
}

fn init_logging(paths: &Paths) {
    let file_appender = tracing_appender::rolling::daily(&paths.log_dir, "pixtrace.log");
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(file_appender)
        .with_ansi(false);
    let stderr_layer = tracing_subscriber::fmt::layer().with_writer(std::io::stderr);
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(stderr_layer)
        .try_init();
}

//! VideoVault desktop shell (Tauri 2).
//!
//! Only typed commands cross into the webview. Which commands a window may
//! call is decided by `capabilities/main.json`; `build.rs` turns that check on
//! for app commands.

pub mod capture_commands;
pub mod commands;
pub mod data_commands;
pub mod diag;
pub mod download_commands;
pub mod engine;
pub mod highlight_commands;
pub mod instance;
pub mod library;
pub mod library_commands;
pub mod meaning;
pub mod media_protocol;
mod model_commands;
pub mod organize_commands;
pub mod player_commands;
pub mod screen_text_commands;
mod search_index_commands;
mod session_commands;
pub mod shorts_commands;
mod suggest_commands;
pub mod thumb_protocol;
pub mod transcript_commands;

use tauri::{Builder, DragDropEvent, Manager, Runtime, WindowEvent};

/// Registers every command on a builder. Shared by `run()` and the IPC tests so
/// both exercise exactly the same handler.
pub fn register<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
        .manage(instance::InstanceState::default())
        .manage(library::LibraryState::default())
        .manage(engine::EngineState::default())
        .manage(meaning::MeaningState::default())
        .manage(suggest_commands::SuggestState::default())
        .invoke_handler(tauri::generate_handler![
            commands::ping,
            commands::get_status,
            commands::get_diagnostics,
            library_commands::list_items,
            library_commands::get_item,
            library_commands::import_media,
            capture_commands::check_url,
            capture_commands::save_url,
            capture_commands::restore_item,
            organize_commands::get_sidebar,
            organize_commands::undo,
            organize_commands::tag_items,
            organize_commands::untag_items,
            organize_commands::add_to_collection,
            organize_commands::remove_from_collection,
            organize_commands::set_favorite,
            organize_commands::set_archived,
            organize_commands::remove_items,
            organize_commands::restore_items,
            organize_commands::delete_items_permanently,
            organize_commands::rename_tag,
            organize_commands::merge_tags,
            organize_commands::delete_tag,
            organize_commands::create_collection,
            organize_commands::rename_collection,
            organize_commands::move_collection,
            organize_commands::delete_collection,
            organize_commands::save_smart_collection,
            organize_commands::delete_smart_collection,
            organize_commands::set_notes,
            organize_commands::list_duplicates,
            organize_commands::preview_merge,
            organize_commands::merge_items,
            organize_commands::dismiss_duplicate,
            organize_commands::list_orphans,
            organize_commands::reimport_orphan,
            organize_commands::delete_orphan,
            data_commands::get_settings,
            data_commands::update_settings,
            data_commands::acknowledge_legal,
            data_commands::finish_onboarding,
            data_commands::get_storage_overview,
            data_commands::choose_media_folder,
            data_commands::export_library,
            data_commands::preview_library_import,
            data_commands::map_import_root,
            data_commands::apply_library_import,
            data_commands::cancel_pending,
            data_commands::backup_library,
            data_commands::list_backups,
            data_commands::inspect_backup,
            data_commands::restore_backup,
            player_commands::get_playback,
            player_commands::save_playback_position,
            player_commands::open_externally,
            player_commands::open_source,
            player_commands::relink_asset,
            download_commands::get_tool_health,
            download_commands::list_jobs,
            download_commands::cancel_job,
            download_commands::retry_job,
            download_commands::remove_partial,
            download_commands::clear_finished_downloads,
            download_commands::get_download_options,
            download_commands::start_download,
            download_commands::fetch_metadata,
            download_commands::get_storage_usage,
            download_commands::set_storage_quota,
            download_commands::move_media_folder,
            download_commands::list_storage_roots,
            download_commands::locate_storage_root,
            session_commands::list_sessions,
            session_commands::connect_session,
            session_commands::set_session_consent,
            session_commands::clear_session,
            session_commands::delete_session,
            session_commands::connect_session_file,
            session_commands::reconnect_session,
            session_commands::verify_session,
            session_commands::open_sign_in,
            session_commands::start_app_sign_in,
            session_commands::finish_app_sign_in,
            session_commands::cancel_app_sign_in,
            model_commands::list_models,
            model_commands::download_model,
            model_commands::verify_model,
            model_commands::remove_model,
            model_commands::get_ai_processing,
            model_commands::clear_finished_ai_jobs,
            search_index_commands::get_search_index,
            search_index_commands::set_embedding_api,
            search_index_commands::clear_embedding_api,
            search_index_commands::build_search_index,
            search_index_commands::cancel_search_index,
            suggest_commands::get_tag_suggest,
            suggest_commands::set_suggest_api,
            suggest_commands::clear_suggest_api,
            suggest_commands::suggest_all,
            suggest_commands::cancel_suggest_all,
            suggest_commands::list_ai_proposals,
            suggest_commands::suggest_tags,
            suggest_commands::decide_ai_proposal,
            suggest_commands::list_ai_proposal_groups,
            suggest_commands::decide_ai_proposals,
            screen_text_commands::get_screen_text,
            screen_text_commands::get_item_screen_text,
            screen_text_commands::read_screen_text,
            screen_text_commands::cancel_screen_text,
            shorts_commands::list_shorts,
            shorts_commands::create_short,
            shorts_commands::update_short,
            shorts_commands::render_short,
            shorts_commands::cancel_short,
            shorts_commands::delete_short,
            shorts_commands::reveal_short,
            highlight_commands::get_highlight_api,
            highlight_commands::set_highlight_api,
            highlight_commands::list_chat_models,
            highlight_commands::clear_highlight_api,
            highlight_commands::list_highlights,
            highlight_commands::suggest_highlights,
            highlight_commands::decide_highlight,
            transcript_commands::list_transcripts,
            transcript_commands::get_transcript,
            transcript_commands::fetch_captions,
            transcript_commands::transcribe_locally,
            transcript_commands::delete_transcript,
            transcript_commands::get_moment,
            transcript_commands::preview_note,
            transcript_commands::export_note
        ])
        // Both protocols answer off the UI thread. On Windows a synchronous
        // handler runs on the window's thread: hundreds of thumbnails (each
        // a database lookup and a file read) kept the window from answering
        // long enough for Windows to ghost it, so it flickered and lost its
        // maximized state.
        .register_asynchronous_uri_scheme_protocol(
            library_commands::THUMB_SCHEME,
            |ctx, request, responder| {
                let app = ctx.app_handle().clone();
                let queued = diag::now_ms();
                let n = thumb_protocol::count_request(request.uri());
                tauri::async_runtime::spawn_blocking(move || {
                    let r = thumb_protocol::handle(&app.state::<library::LibraryState>(), &request);
                    thumb_protocol::count_answer(n, r.status().as_u16(), diag::now_ms() - queued);
                    responder.respond(r)
                });
            },
        )
        // Library media by asset id (F2.4). The E2E build also serves the
        // playback matrix folder by file name (ADR-0004).
        .register_asynchronous_uri_scheme_protocol(media_protocol::SCHEME, {
            let e2e_root = std::sync::Arc::new(e2e_media_root());
            move |ctx, request, responder| {
                let app = ctx.app_handle().clone();
                let e2e_root = e2e_root.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    responder.respond(media_protocol::dispatch(
                        &app.state::<library::LibraryState>(),
                        e2e_root.as_deref(),
                        &request,
                    ))
                });
            }
        })
}

/// `VV_E2E_PICK`, only in the E2E test build: the paths the native file
/// dialog stands for, so a real-window test can import without clicking a
/// system dialog. The shipped build always shows the dialog.
pub(crate) fn e2e_picked() -> Option<Vec<std::path::PathBuf>> {
    if !cfg!(feature = "e2e-cdp") {
        return None;
    }
    std::env::var_os("VV_E2E_PICK").map(|v| std::env::split_paths(&v).collect())
}

/// `VV_E2E_MEDIA_DIR`, only in the E2E test build.
fn e2e_media_root() -> Option<std::path::PathBuf> {
    if !cfg!(feature = "e2e-cdp") {
        return None;
    }
    std::env::var_os("VV_E2E_MEDIA_DIR")
        .and_then(|d| std::path::PathBuf::from(d).canonicalize().ok())
}

pub fn run() {
    diag::start();
    #[allow(unused_mut)]
    let mut context = tauri::generate_context!();
    #[cfg(feature = "e2e-cdp")]
    e2e::enable_cdp(context.config_mut());
    // The plugin goes first: a second launch must exit before anything else
    // starts (ADR-0008).
    let mut builder = Builder::default();
    if !single_instance_disabled() {
        builder = builder.plugin(tauri_plugin_single_instance::init(
            instance::on_second_launch,
        ));
    }
    #[allow(unused_mut)]
    let mut builder = register(builder)
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            if let Ok(dir) = instance::data_dir(app.handle()) {
                diag::open(&dir);
            }
            diag::log("setup start");
            instance::take_library_lock(app.handle())?;
            let r = diag::timed("open_library", 0, || library::open_library(app.handle()));
            diag::log("setup end");
            r
        })
        // Files dropped on the window go to import from here; the webview
        // never handles their paths (ADR-0013).
        // A second "page load Finished" means the webview reloaded.
        .on_page_load(|_, payload| {
            diag::log(&format!("page load {:?}", payload.event()));
        })
        .on_window_event(|window, event| match event {
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => {
                library::import_dropped(window.app_handle(), paths.clone());
            }
            WindowEvent::Resized(s) => diag::log(&format!(
                "window resized {}x{} maximized={:?} minimized={:?}",
                s.width,
                s.height,
                window.is_maximized().ok(),
                window.is_minimized().ok()
            )),
            WindowEvent::Moved(p) => diag::log(&format!("window moved {},{}", p.x, p.y)),
            WindowEvent::Focused(f) => diag::log(&format!("window focused={f}")),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                diag::log(&format!("window scale {scale_factor}"))
            }
            WindowEvent::CloseRequested { .. } => diag::log("window close requested"),
            WindowEvent::Destroyed => diag::log("window destroyed"),
            _ => {}
        });
    builder
        .run(context)
        .expect("error while running VideoVault");
}

/// E2E only: `VV_E2E_NO_SINGLE_INSTANCE=1` leaves out the plugin so the
/// library lock, the second layer, can be tested in the real app.
fn single_instance_disabled() -> bool {
    cfg!(feature = "e2e-cdp") && std::env::var_os("VV_E2E_NO_SINGLE_INSTANCE").is_some()
}

/// Test-only hook (feature `e2e-cdp`, ADR-0001). WebView2 ignores
/// WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS when the app passes its own browser
/// arguments, which Tauri always does, so the port has to be set here.
#[cfg(feature = "e2e-cdp")]
mod e2e {
    /// Tauri/wry's default WebView2 arguments; setting our own replaces them.
    const WRY_DEFAULT_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";

    pub fn enable_cdp(config: &mut tauri::Config) {
        let Ok(port) = std::env::var("VV_E2E_CDP_PORT") else {
            return;
        };
        let Ok(port) = port.parse::<u16>() else {
            return;
        };
        for window in &mut config.app.windows {
            window.additional_browser_args =
                Some(format!("{WRY_DEFAULT_ARGS} --remote-debugging-port={port}"));
        }
    }
}

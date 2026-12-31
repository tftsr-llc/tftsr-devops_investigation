// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

// async-trait's generated Pin<Box<dyn Future>> return type is already
// #[must_use]; this nightly clippy's double_must_use lint then flags the
// trait's own #[must_use] (added by the async_trait macro itself, not by
// us) as redundant. False positive on every #[async_trait] trait in this
// crate — not a real redundant-must-use bug anywhere in our code.
#![allow(clippy::double_must_use)]

pub mod ai;
pub mod audit;
pub mod audit_offload;

pub mod cli;
pub mod collect;
pub mod commands;
pub mod db;
pub mod db_drivers;
pub mod docs;
pub mod integrations;
pub mod kube;
pub mod licensing;
pub mod mcp;
pub mod metrics;
pub mod ollama;
pub mod pii;
pub mod proxmox;
pub mod remote;
pub mod secure_storage;
pub mod shell;
pub mod state;
pub mod team;
pub mod tiiny;
#[cfg(feature = "web")]
pub mod web;

/// The window system behind `AppHandle`. The web edition has no window, so it
/// runs the same commands on Tauri's headless runtime.
#[cfg(not(feature = "web"))]
pub type AppRuntime = tauri::Wry;
#[cfg(feature = "web")]
pub type AppRuntime = tauri::test::MockRuntime;

use sha2::{Digest, Sha256};
use state::AppState;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

type LogReloadHandle = tracing_subscriber::reload::Handle<EnvFilter, tracing_subscriber::Registry>;

static LOG_FILTER_HANDLE: OnceLock<LogReloadHandle> = OnceLock::new();
static LOG_FILE_GUARD: OnceLock<tracing_appender::non_blocking::WorkerGuard> = OnceLock::new();

fn default_log_directive(debug_logging_enabled: bool) -> &'static str {
    if debug_logging_enabled {
        "debug"
    } else {
        "info"
    }
}

fn build_default_log_filter(debug_logging_enabled: bool) -> EnvFilter {
    EnvFilter::new(default_log_directive(debug_logging_enabled))
}

#[cfg(unix)]
fn secure_log_directory(log_dir: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    std::fs::set_permissions(log_dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("failed to set permissions on log directory {log_dir:?}: {e}"))
}

#[cfg(not(unix))]
fn secure_log_directory(_log_dir: &Path) -> Result<(), String> {
    Ok(())
}

fn init_tracing(data_dir: &Path) -> Result<(), String> {
    let log_dir = data_dir.join("logs");
    std::fs::create_dir_all(&log_dir)
        .map_err(|e| format!("failed to create log directory {log_dir:?}: {e}"))?;
    secure_log_directory(&log_dir)?;

    let file_appender = tracing_appender::rolling::daily(log_dir, "backend.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    let initial_filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| build_default_log_filter(false));
    let (filter_layer, filter_handle) = tracing_subscriber::reload::Layer::new(initial_filter);

    tracing_subscriber::registry()
        .with(filter_layer)
        .with(tracing_subscriber::fmt::layer())
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(non_blocking)
                .with_ansi(false),
        )
        .try_init()
        .map_err(|e| format!("failed to initialize tracing subscriber: {e}"))?;

    let _ = LOG_FILTER_HANDLE.set(filter_handle);
    let _ = LOG_FILE_GUARD.set(guard);
    Ok(())
}

fn init_tracing_fallback() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| build_default_log_filter(false)),
        )
        .try_init();
}

pub fn set_debug_logging_enabled(enabled: bool) -> Result<(), String> {
    let handle = LOG_FILTER_HANDLE
        .get()
        .ok_or_else(|| "logging subscriber is not initialized".to_string())?;
    handle
        .reload(build_default_log_filter(enabled))
        .map_err(|e| format!("failed to update log filter: {e}"))
}

#[cfg(not(feature = "web"))]
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    configure(tauri::Builder::default())
        .run(tauri::generate_context!())
        .expect("Error running Troubleshooting and RCA Assistant application");
}

/// Open the data directory and register state, plugins, background tasks and
/// every command. Shared by the desktop app and the web server.
pub(crate) fn configure(builder: tauri::Builder<AppRuntime>) -> tauri::Builder<AppRuntime> {
    // Determine data directory
    let data_dir = crate::state::get_app_data_dir()
        .unwrap_or_else(|| std::path::PathBuf::from("./tftsr-data"));
    if let Err(e) = init_tracing(&data_dir) {
        init_tracing_fallback();
        tracing::warn!("Falling back to console-only logging: {e}");
    }

    tracing::info!("Starting Troubleshooting and RCA Assistant application");

    // Initialize database
    let conn = db::connection::init_db(&data_dir).expect("Failed to initialize database");
    tracing::info!("Database initialized at {data_dir:?}");
    collect::store::start_up(&conn, &data_dir);

    // Also purges decrypted kubeconfigs left behind by a previous run.
    if let Err(e) = shell::session_kubeconfig::init(&data_dir) {
        tracing::warn!("{e}");
    }

    // Must be in place before anything can hand a kubeconfig to kubectl.
    match shell::kubeconfig_sync::load_settings(&conn) {
        Ok(s) => shell::kubeconfig::set_verify_certificates(s.verify_certificates),
        Err(e) => {
            // Unknown preference: keep verification on rather than guess "off".
            shell::kubeconfig::set_verify_certificates(true);
            tracing::warn!("Failed to load kubeconfig settings: {e}");
        }
    }

    // Initialize database pool manager
    let db_pool_manager = Arc::new(tokio::sync::Mutex::new(
        crate::db_drivers::DatabasePoolManager::new(),
    ));

    let app_state = AppState {
        db: Arc::new(Mutex::new(conn)),
        settings: Arc::new(Mutex::new(state::AppSettings::default())),
        app_data_dir: data_dir.clone(),
        integration_webviews: Arc::new(Mutex::new(std::collections::HashMap::new())),
        mcp_connections: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        session_allowlist: Arc::new(Mutex::new(Vec::new())),
        pending_approvals: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        clusters: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        proxmox_clusters: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        port_forwards: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        refresh_registry: Arc::new(tokio::sync::Mutex::new(crate::kube::RefreshRegistry::new())),
        watchers: Arc::new(Mutex::new(std::collections::HashMap::new())),
        log_streams: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
        pty_sessions: Arc::new(crate::shell::SessionManager::new()),
        rdp_manager: Arc::new(std::sync::Mutex::new(crate::remote::rdp::RdpManager::new())),
        db_pool_manager,
        license_state: Arc::new(Mutex::new(None)),
        team: Arc::new(crate::team::TeamRuntime::new()),
        offload: Arc::new(crate::audit_offload::OffloadRuntime::new()),
    };
    let stronghold_salt = format!(
        "tftsr-stronghold-salt-v1-{:x}",
        Sha256::digest(data_dir.to_string_lossy().as_bytes())
    );

    let builder = builder
        .plugin(
            tauri_plugin_stronghold::Builder::new(move |password| {
                let mut hasher = Sha256::new();
                hasher.update(password);
                hasher.update(stronghold_salt.as_bytes());
                hasher.finalize().to_vec()
            })
            .build(),
        )
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_http::init());

    // These need a desktop session; the browser provides its own equivalents.
    #[cfg(not(feature = "web"))]
    let builder = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init());

    builder
        .manage(app_state)
        .setup(|app| {
            let handle = app.handle().clone();

            // Initialize MCP servers
            tauri::async_runtime::spawn(async move {
                if let Err(e) = crate::mcp::discovery::init_all_servers(&handle).await {
                    tracing::warn!("MCP startup discovery error: {e}");
                }
            });

            // Import kubeconfigs from ~/.kube and the watched directory, then
            // keep watching.
            shell::kubeconfig_sync::spawn(app.handle().clone());

            // Online license revalidation (no-ops for offline-mode/no-license installs)
            crate::licensing::scheduler::spawn(app.handle().clone());

            // Resume team sharing (Phase 7) if it was enabled and the node is
            // entitled — best-effort, never blocks launch.
            let team_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                use tauri::Manager;
                let state = team_handle.state::<AppState>();
                crate::team::commands::resume_if_enabled(&state).await;
            });

            // Resume audit offload (Phase 8) if enabled + entitled.
            let offload_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                use tauri::Manager;
                let state = offload_handle.state::<AppState>();
                crate::audit_offload::commands::resume_if_enabled(&state).await;
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // DB / Issue CRUD
            commands::db::create_issue,
            commands::db::get_issue,
            commands::db::update_issue,
            commands::db::delete_issue,
            commands::db::list_issues,
            commands::db::search_issues,
            commands::db::get_issue_messages,
            commands::db::add_five_why,
            commands::db::update_five_why,
            commands::db::add_timeline_event,
            commands::db::get_timeline_events,
            commands::db::load_clusters,
            commands::db::load_port_forwards,
            // Database Management - Connection Management
            commands::database::create_database_connection,
            commands::database::update_database_connection,
            commands::database::delete_database_connection,
            commands::database::list_database_connections,
            commands::database::test_database_connection,
            commands::database::execute_database_query,
            commands::database::get_databases,
            commands::database::get_schema,
            commands::database::get_tables,
            commands::database::get_table_schema,
            commands::database::begin_transaction,
            commands::database::commit_transaction,
            commands::database::rollback_transaction,
            commands::database::get_query_history,
            commands::database::search_query_history,
            commands::database::create_query_bookmark,
            commands::database::list_query_bookmarks,
            commands::database::delete_query_bookmark,
            // Database Management - Import/Export/Visualization
            commands::database::import_csv_data,
            commands::database::import_json_data,
            commands::database::export_query_results,
            commands::database::generate_er_diagram,
            commands::database::preview_csv_file,
            commands::database::preview_json_file,
            // Database Management - Inline CRUD & Query Plans
            commands::database::update_table_rows,
            commands::database::explain_query,
            commands::database::establish_db_ssh_tunnel,
            commands::database::verify_db_ssh_tunnel,
            commands::database::get_db_ssh_config,
            commands::jump_server::load_jump_server_config,
            commands::jump_server::save_jump_server_config,
            commands::jump_server::test_jump_server_connection,
            // Table browser
            commands::table_browser::browse_table_data,
            commands::table_browser::get_table_row_count,
            commands::table_browser::get_table_metadata,
            commands::table_browser::insert_table_row,
            commands::table_browser::update_table_row,
            commands::table_browser::delete_table_row,
            // Analysis / PII
            commands::analysis::upload_log_file,
            commands::analysis::save_dropped_file,
            commands::analysis::delete_log_file,
            commands::analysis::upload_log_file_by_content,
            commands::analysis::detect_pii,
            commands::analysis::scan_text_for_pii,
            commands::analysis::apply_redactions,
            commands::analysis::get_log_file_content,
            commands::analysis::list_all_log_files,
            commands::image::upload_image_attachment,
            commands::image::upload_image_attachment_by_content,
            commands::image::list_image_attachments,
            commands::image::delete_image_attachment,
            commands::image::upload_paste_image,
            commands::image::get_image_attachment_data,
            commands::image::list_all_image_attachments,
            commands::image::upload_file_to_datastore,
            commands::image::upload_file_to_datastore_any,
            // AI
            commands::ai::analyze_logs,
            commands::ai::chat_message,
            commands::ai::test_provider_connection,
            commands::ai::detect_tool_calling_support,
            commands::ai::list_providers,
            commands::ai::list_provider_models,
            commands::system::save_ai_provider,
            commands::system::load_ai_providers,
            commands::system::delete_ai_provider,
            // Tiiny device
            commands::tiiny::discover_tiiny,
            commands::tiiny::identify_tiiny,
            commands::tiiny::get_tiiny_status,
            commands::tiiny::load_tiiny_model,
            commands::tiiny::unload_tiiny_model,
            // Docs
            commands::docs::generate_rca,
            commands::docs::generate_postmortem,
            commands::docs::update_document,
            commands::docs::export_document,
            // Integrations
            commands::integrations::test_confluence_connection,
            commands::integrations::publish_to_confluence,
            commands::integrations::test_servicenow_connection,
            commands::integrations::create_servicenow_incident,
            commands::integrations::test_azuredevops_connection,
            commands::integrations::create_azuredevops_workitem,
            commands::integrations::initiate_oauth,
            commands::integrations::handle_oauth_callback,
            commands::integrations::authenticate_with_webview,
            commands::integrations::extract_cookies_from_webview,
            commands::integrations::save_manual_token,
            commands::integrations::save_integration_config,
            commands::integrations::get_integration_config,
            commands::integrations::get_all_integration_configs,
            // Remote Desktop
            commands::remote::list_remote_connections,
            commands::remote::get_remote_connection,
            commands::remote::create_remote_connection,
            commands::remote::update_remote_connection,
            commands::remote::delete_remote_connection,
            commands::remote::start_rdp_session,
            commands::remote::stop_rdp_session,
            commands::remote::get_rdp_session,
            commands::remote::resize_rdp_session,
            commands::remote::get_rdp_diagnostics,
            // Proxmox - Core Management (Phase 1)
            commands::proxmox::list_auth_realms,
            commands::proxmox::add_ldap_realm,
            commands::proxmox::add_ad_realm,
            commands::proxmox::add_openid_realm,
            commands::proxmox::list_acme_accounts,
            commands::proxmox::register_acme_account,
            commands::proxmox::get_acme_challenges,
            commands::proxmox::request_acme_certificate,
            commands::proxmox::list_apt_updates,
            commands::proxmox::refresh_apt_cache,
            commands::proxmox::list_apt_repositories,
            commands::proxmox::get_shell_ticket,
            commands::proxmox::list_certificates,
            commands::proxmox::upload_certificate,
            commands::proxmox::get_certificate,
            // Proxmox - Advanced Management (Phase 2)
            commands::proxmox::list_firewall_rules,
            commands::proxmox::add_firewall_rule,
            commands::proxmox::delete_firewall_rule,
            commands::proxmox::list_sdn_controllers,
            commands::proxmox::list_sdn_vnets,
            commands::proxmox::list_sdn_zones,
            // Proxmox - Network Management (Phase 3)
            commands::proxmox::list_ceph_clusters,
            commands::proxmox::get_ceph_cluster_status,
            // Proxmox - Advanced Operations (Phase 4)
            commands::proxmox::migrate_vm,
            commands::proxmox::list_migration_status,
            commands::proxmox::list_updates,
            commands::proxmox::refresh_updates,
            commands::proxmox::install_updates,
            commands::proxmox::list_tasks,
            commands::proxmox::get_task_status,
            commands::proxmox::stop_task,
            commands::proxmox::get_proxmox_task_log,
            commands::proxmox::search_task_logs,
            // Proxmox - Infrastructure (Phase 5)
            commands::proxmox::get_metrics_summary,
            commands::proxmox::list_metric_collections,
            // Proxmox - HA Management (Phase 6)
            commands::proxmox::list_ha_groups,
            commands::proxmox::create_ha_group,
            commands::proxmox::update_ha_group,
            commands::proxmox::delete_ha_group,
            commands::proxmox::list_ha_resources,
            commands::proxmox::enable_ha_resource,
            // Proxmox - ACL / Users / Realms (Phase 7)
            commands::proxmox::list_acls,
            commands::proxmox::list_users,
            commands::proxmox::list_realms,
            // Proxmox - Cluster Notes (Phase 8)
            commands::proxmox::get_cluster_notes,
            commands::proxmox::update_cluster_notes,
            // Proxmox - Resource Search (Phase 9)
            commands::proxmox::search_proxmox_resources,
            // Proxmox - Node Status (Phase 10)
            commands::proxmox::get_node_status,
            // Proxmox - Syslog (Phase 11)
            commands::proxmox::get_syslog,
            // Proxmox - Network Interfaces (Phase 12)
            commands::proxmox::list_network_interfaces,
            commands::proxmox::create_network_interface,
            commands::proxmox::update_network_interface,
            commands::proxmox::delete_network_interface,
            // Proxmox - VM Snapshots (Phase 12b)
            commands::proxmox::list_proxmox_snapshots,
            commands::proxmox::create_proxmox_snapshot,
            commands::proxmox::delete_proxmox_snapshot,
            commands::proxmox::rollback_proxmox_snapshot,
            commands::proxmox::list_iso_images,
            commands::proxmox::upload_iso_image,
            // Proxmox - Subscription (Phase 14)
            commands::proxmox::get_subscription_status,
            // Proxmox - Cluster Tasks (Phase 15)
            commands::proxmox::list_cluster_tasks,
            // Proxmox - Existing
            commands::proxmox::add_proxmox_cluster,
            commands::proxmox::remove_proxmox_cluster,
            commands::proxmox::update_proxmox_cluster,
            commands::proxmox::ping_proxmox_cluster,
            commands::proxmox::connect_proxmox_cluster,
            commands::proxmox::disconnect_proxmox_cluster,
            commands::proxmox::list_proxmox_clusters,
            commands::proxmox::get_proxmox_cluster,
            commands::proxmox::list_proxmox_vms,
            commands::proxmox::list_proxmox_containers,
            commands::proxmox::get_proxmox_vm,
            commands::proxmox::start_proxmox_vm,
            commands::proxmox::stop_proxmox_vm,
            commands::proxmox::reboot_proxmox_vm,
            commands::proxmox::shutdown_proxmox_vm,
            commands::proxmox::resume_proxmox_vm,
            commands::proxmox::suspend_proxmox_vm,
            commands::proxmox::clone_vm,
            commands::proxmox::delete_vm,
            commands::proxmox::list_proxmox_nodes,
            commands::proxmox::create_proxmox_vm,
            commands::proxmox::list_proxmox_backup_jobs,
            commands::proxmox::list_proxmox_datastores,
            commands::proxmox::get_proxmox_storage_config,
            commands::proxmox::update_proxmox_storage,
            commands::proxmox::delete_proxmox_storage,
            commands::proxmox::trigger_proxmox_backup_job,
            commands::proxmox::list_ceph_pools,
            commands::proxmox::create_ceph_pool,
            commands::proxmox::list_ceph_osd,
            commands::proxmox::get_ceph_health,
            // System / Settings
            commands::system::check_ollama_installed,
            commands::system::get_ollama_install_guide,
            commands::system::list_ollama_models,
            commands::system::pull_ollama_model,
            commands::system::delete_ollama_model,
            commands::system::detect_hardware,
            commands::system::recommend_models,
            commands::system::get_settings,
            commands::system::update_settings,
            commands::system::get_audit_log,
            commands::system::get_app_version,
            commands::system::set_sudo_password,
            commands::system::get_sudo_config_status,
            commands::system::test_sudo_password,
            commands::system::clear_sudo_password,
            commands::system::check_app_updates,
            commands::system::install_app_updates,
            // MCP Servers
            mcp::commands::list_mcp_servers,
            mcp::commands::create_mcp_server,
            mcp::commands::update_mcp_server,
            mcp::commands::delete_mcp_server,
            mcp::commands::toggle_mcp_server,
            mcp::commands::discover_mcp_server,
            mcp::commands::get_mcp_server_status,
            mcp::commands::initiate_mcp_oauth,
            // Shell Execution
            commands::shell::upload_kubeconfig,
            commands::shell::list_kubeconfigs,
            commands::shell::activate_kubeconfig,
            commands::shell::delete_kubeconfig,
            commands::shell::get_kubeconfig_sync_settings,
            commands::shell::set_kubeconfig_watch_dir,
            commands::shell::set_kubeconfig_verify_certificates,
            commands::shell::sync_kubeconfigs,
            commands::shell::respond_to_shell_approval,
            // Forensic evidence
            commands::evidence::list_evidence_targets,
            commands::evidence::save_evidence_target,
            commands::evidence::delete_evidence_target,
            commands::evidence::test_evidence_target,
            commands::evidence::confirm_evidence_host_key,
            commands::evidence::forget_evidence_host_key,
            commands::evidence::collect_evidence,
            commands::evidence::list_evidence,
            commands::evidence::export_evidence,
            commands::evidence::list_evidence_files,
            commands::evidence::read_evidence_file,
            commands::shell::list_shell_allowlist,
            commands::shell::add_shell_allowlist_entry,
            commands::shell::remove_shell_allowlist_entry,
            commands::shell::list_command_executions,
            commands::shell::check_kubectl_installed,
            commands::shell::get_classifier_rules,
            // PTY Sessions
            commands::shell::start_pty_exec_session,
            commands::shell::start_pty_attach_session,
            commands::shell::start_pty_shell_session,
            commands::shell::send_pty_stdin,
            commands::shell::resize_pty_session,
            commands::shell::terminate_pty_session,
            commands::shell::list_pty_sessions,
            // Local Terminal Tool (Feature 2)
            commands::shell::start_local_terminal_session,
            // Kubernetes Management
            commands::kube::add_cluster,
            commands::kube::connect_cluster_from_kubeconfig,
            commands::kube::test_kubectl_connection,
            commands::kube::remove_cluster,
            commands::kube::list_clusters,
            commands::kube::start_port_forward,
            commands::kube::stop_port_forward,
            commands::kube::list_port_forwards,
            commands::kube::delete_port_forward,
            commands::kube::shutdown_port_forwards,
            commands::kube::test_cluster_connection,
            commands::kube::discover_pods,
            // Kubernetes Resource Discovery
            commands::kube::list_namespaces,
            commands::kube::list_pods,
            commands::kube::list_services,
            commands::kube::list_deployments,
            commands::kube::list_statefulsets,
            commands::kube::list_daemonsets,
            // Additional Kubernetes Resource Discovery
            commands::kube::list_replicasets,
            commands::kube::list_jobs,
            commands::kube::list_cronjobs,
            commands::kube::list_configmaps,
            commands::kube::list_secrets,
            commands::kube::list_nodes,
            commands::kube::list_events,
            commands::kube::list_ingresses,
            commands::kube::list_persistentvolumeclaims,
            commands::kube::list_persistentvolumes,
            commands::kube::list_serviceaccounts,
            commands::kube::list_roles,
            commands::kube::list_clusterroles,
            commands::kube::list_rolebindings,
            commands::kube::list_clusterrolebindings,
            commands::kube::list_horizontalpodautoscalers,
            commands::kube::list_storageclasses,
            commands::kube::list_networkpolicies,
            commands::kube::list_resourcequotas,
            commands::kube::list_limitranges,
            // Kubernetes Resource Management
            commands::kube::get_pod_logs,
            commands::kube::scale_deployment,
            commands::kube::restart_deployment,
            commands::kube::delete_resource,
            commands::kube::exec_pod,
            // Additional Kubernetes Resource Management
            commands::kube::cordon_node,
            commands::kube::uncordon_node,
            commands::kube::drain_node,
            commands::kube::rollback_deployment,
            commands::kube::create_resource,
            commands::kube::edit_resource,
            // Phase 4: Additional Resource Discovery
            commands::kube::list_replicationcontrollers,
            commands::kube::list_poddisruptionbudgets,
            commands::kube::list_priorityclasses,
            commands::kube::list_runtimeclasses,
            commands::kube::list_leases,
            commands::kube::list_mutatingwebhookconfigurations,
            commands::kube::list_validatingwebhookconfigurations,
            commands::kube::list_endpoints,
            commands::kube::list_endpointslices,
            commands::kube::list_ingressclasses,
            commands::kube::list_namespaces_resource,
            commands::kube::list_crds,
            commands::kube::list_custom_resources,
            // Phase 5: Action Commands
            commands::kube::force_delete_resource,
            commands::kube::describe_resource,
            commands::kube::get_resource_yaml,
            commands::kube::attach_pod,
            commands::kube::restart_statefulset,
            commands::kube::restart_daemonset,
            commands::kube::scale_statefulset,
            commands::kube::scale_replicaset,
            commands::kube::scale_replicationcontroller,
            commands::kube::suspend_cronjob,
            commands::kube::resume_cronjob,
            commands::kube::trigger_cronjob,
            commands::kube::create_namespace,
            commands::kube::delete_namespace,
            // Phase 6: Log Streaming
            commands::kube::stream_pod_logs,
            commands::kube::stop_log_stream,
            commands::kube::save_log_file,
            // Phase 7: Helm Commands
            commands::kube::helm_list_repos,
            commands::kube::helm_add_repo,
            commands::kube::helm_update_repos,
            commands::kube::helm_search_repo,
            commands::kube::helm_list_releases,
            commands::kube::helm_uninstall,
            commands::kube::helm_rollback,
            // Kubernetes Metrics
            commands::metrics::get_pod_metrics,
            commands::metrics::get_node_metrics,
            // Proxmox HA resource management
            commands::proxmox::disable_ha_resource,
            commands::proxmox::delete_ha_resource,
            commands::proxmox::update_ha_resource,
            // Proxmox Firewall Rule Update
            commands::proxmox::update_proxmox_firewall_rule,
            // Proxmox SDN CRUD
            commands::proxmox::create_sdn_zone,
            commands::proxmox::update_sdn_zone,
            commands::proxmox::delete_sdn_zone,
            commands::proxmox::create_sdn_vnet,
            commands::proxmox::update_sdn_vnet,
            commands::proxmox::delete_sdn_vnet,
            // Proxmox Backup Job CRUD
            commands::proxmox::create_proxmox_backup_job,
            commands::proxmox::update_proxmox_backup_job,
            commands::proxmox::delete_proxmox_backup_job,
            // Proxmox LXC Container Power
            commands::proxmox::start_proxmox_container,
            commands::proxmox::stop_proxmox_container,
            commands::proxmox::reboot_proxmox_container,
            commands::proxmox::shutdown_proxmox_container,
            commands::proxmox::suspend_proxmox_container,
            commands::proxmox::resume_proxmox_container,
            // Proxmox ACL CRUD
            commands::proxmox::create_proxmox_acl,
            commands::proxmox::delete_proxmox_acl,
            // Proxmox User CRUD
            commands::proxmox::create_proxmox_user,
            commands::proxmox::update_proxmox_user,
            commands::proxmox::delete_proxmox_user,
            // Proxmox Realm CRUD
            commands::proxmox::create_proxmox_realm,
            commands::proxmox::update_proxmox_realm,
            commands::proxmox::delete_proxmox_realm,
            // Proxmox Node Administration
            commands::proxmox::get_node_dns,
            commands::proxmox::update_node_dns,
            commands::proxmox::get_node_time,
            commands::proxmox::update_node_time,
            commands::proxmox::reboot_node,
            commands::proxmox::shutdown_node,
            commands::proxmox::get_node_journal,
            commands::proxmox::get_node_report,
            commands::proxmox::reload_network_config,
            // Proxmox VM/Container Config
            commands::proxmox::get_vm_config,
            commands::proxmox::get_vm_pending_config,
            commands::proxmox::remote_migrate_vm,
            commands::proxmox::start_remote_migration,
            commands::proxmox::open_vnc_console,
            commands::proxmox::open_lxc_console,
            commands::proxmox::open_node_shell,
            commands::proxmox::get_container_config,
            commands::proxmox::create_proxmox_container,
            // Proxmox RRD Metrics
            commands::proxmox::get_node_rrd_data,
            commands::proxmox::get_vm_rrd_data,
            commands::proxmox::get_storage_rrd_data,
            // Proxmox Ceph Advanced
            commands::proxmox::list_ceph_monitors,
            commands::proxmox::list_ceph_managers,
            commands::proxmox::list_cephfs,
            commands::proxmox::get_ceph_flags,
            commands::proxmox::set_ceph_flag,
            commands::proxmox::create_ceph_monitor,
            commands::proxmox::delete_ceph_monitor,
            commands::proxmox::create_ceph_manager,
            commands::proxmox::delete_ceph_manager,
            commands::proxmox::ceph_service_action,
            // Proxmox Firewall (cluster + guest level)
            commands::proxmox::list_cluster_firewall_rules,
            commands::proxmox::get_cluster_firewall_status,
            commands::proxmox::list_guest_firewall_rules,
            commands::proxmox::add_guest_firewall_rule,
            commands::proxmox::delete_guest_firewall_rule,
            // Proxmox TFA Management
            commands::proxmox::list_tfa_entries,
            commands::proxmox::add_tfa_entry,
            commands::proxmox::delete_tfa_entry,
            // Proxmox User API Tokens
            commands::proxmox::list_user_tokens,
            commands::proxmox::create_user_token,
            commands::proxmox::delete_user_token,
            // Proxmox PBS Management
            commands::proxmox::list_pbs_datastores,
            commands::proxmox::get_pbs_datastore_status,
            commands::proxmox::list_pbs_namespaces,
            commands::proxmox::list_pbs_snapshots,
            commands::proxmox::list_pbs_tasks,
            commands::proxmox::get_pbs_node_status,
            // Proxmox Subscription Update
            commands::proxmox::update_subscription,
            // Licensing
            licensing::commands::activate_license,
            licensing::commands::import_offline_license,
            licensing::commands::license_status,
            licensing::commands::deactivate_license,
            licensing::commands::license_enforcement_enabled,
            // Team shared audit trail (Phase 7)
            team::commands::team_status,
            team::commands::team_set_enabled,
            team::commands::team_set_display_name,
            team::commands::team_list_peers,
            team::commands::team_pair_peer,
            team::commands::team_unpair_peer,
            team::commands::team_list_peer_audit,
            team::commands::team_list_peer_issues,
            team::commands::team_verify_peer_chain,
            // Enterprise audit offload (Phase 8)
            audit_offload::commands::offload_status,
            audit_offload::commands::offload_save_config,
            audit_offload::commands::offload_test_connection,
            audit_offload::commands::offload_set_enabled,
        ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_log_directive_uses_info_by_default() {
        assert_eq!(default_log_directive(false), "info");
    }

    #[test]
    fn test_default_log_directive_uses_debug_when_enabled() {
        assert_eq!(default_log_directive(true), "debug");
    }
}

/// Guard: the packaged app must ship the WebView inspector.
///
/// Moved here from `tests/devtools_feature.rs` (a separate integration-test
/// binary) per PR #247 review: `cargo test` already links six separate test
/// binaries in this crate — the `[profile.test]` comment in Cargo.toml
/// documents that count as consistent with the DinD OOM kills seen in CI's
/// 2GiB-limited test job — and this test needs nothing from the crate but
/// `std::fs` plus `CARGO_MANIFEST_DIR`, so it costs nothing to run as a unit
/// test instead of an eighth linked binary.
///
/// This is a deliberate, TEMPORARY beta-debugging guard, not a permanent
/// posture — see the `devtools` note on the `tauri` dependency in Cargo.toml.
/// Delete this module in the same commit that drops the feature.
#[cfg(test)]
mod devtools_feature_tests {
    use std::fs;
    use std::path::PathBuf;

    fn manifest_text() -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
    }

    /// The `tauri` dependency must request the `devtools` feature.
    ///
    /// Asserted against the manifest text rather than `cfg!(feature = ...)`:
    /// `devtools` belongs to the `tauri` crate, not this one, so no `cfg` in
    /// our own code can observe it. Reading the manifest is the only way to
    /// pin it.
    #[test]
    fn tauri_dependency_enables_devtools_so_release_builds_are_inspectable() {
        let manifest = manifest_text();

        let tauri_line = manifest
            .lines()
            .map(str::trim)
            .find(|line| line.starts_with("tauri = "))
            .expect("src-tauri/Cargo.toml must declare a `tauri = ...` dependency");

        assert!(
            tauri_line.contains("\"devtools\""),
            "the `tauri` dependency must enable the `devtools` feature so the packaged \
             (release) app exposes a WebView inspector — without it a user-reported \
             runtime bug cannot be diagnosed at all. Found: {tauri_line}"
        );
    }

    /// The tradeoff must stay documented next to the switch.
    ///
    /// Enabling devtools ships an inspector to end users. That is an accepted,
    /// temporary cost for a beta debugging cycle, but an undocumented
    /// `features = ["devtools"]` reads as an accident and would be silently
    /// carried into a stable release. Pin the rationale to the manifest so the
    /// next reader knows it was a decision.
    #[test]
    fn the_devtools_tradeoff_is_documented_in_the_manifest() {
        let manifest = manifest_text();
        let idx = manifest
            .find("tauri = ")
            .expect("src-tauri/Cargo.toml must declare a `tauri = ...` dependency");

        // Comment block immediately preceding the dependency line.
        let preamble = &manifest[..idx];
        let comment_block: String = preamble
            .lines()
            .rev()
            .take_while(|line| line.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();

        assert!(
            comment_block.contains("devtools"),
            "the comment block above the `tauri` dependency must explain why \
             `devtools` is enabled and that it exposes an inspector to end users"
        );
    }
}

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use mcp_apiserver::openapi::import_openapi_spec;
use mcp_config::app::{ApiServerAppConfig, DatabaseConfig, GatewayAppConfig, TracingConfig};
use mcp_config::mcp::validate_mcp_configs;
use mcp_gateway_bin::mock_server::mock_server_router;
use mcp_gateway_bin::telemetry::init_telemetry_from_config;
use mcp_gateway_bin::{RunMode, ServerOptions, build_app_with_stdio, build_config_store};
use mcp_store::migration::{connect_for_migration, migration_status, run_migrations};
use mcp_template::{TemplateContext, preprocess_response_data, render_template};
use serde_json::Value;
use tokio::net::TcpListener;

enum CliAction {
    Run {
        opts: Box<ServerOptions>,
        conf_path: Option<PathBuf>,
        port_override: Option<u16>,
        pid_override: Option<PathBuf>,
        mcp_refresh_interval: Option<String>,
        mcp_cache_ttl: Option<String>,
        skip_migrate: bool,
    },
    Version,
    Migrate {
        action: String,
        conf: Option<PathBuf>,
    },
    Reload {
        conf: Option<PathBuf>,
        pid: Option<PathBuf>,
    },
    Test {
        conf: Option<PathBuf>,
        config_dir: Option<PathBuf>,
    },
    ConvertOpenApi {
        input: String,
        format: String,
        output: Option<PathBuf>,
        name: String,
        tenant: String,
        prefix: String,
    },
    RenderTemplate {
        template: String,
        response_body: Option<PathBuf>,
        args: Option<PathBuf>,
        config: Option<PathBuf>,
    },
    MockServer {
        host: String,
        port: u16,
    },
}

fn parse_args() -> Result<CliAction, String> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(first) = args.first().map(String::as_str) {
        match first {
            "version" => return Ok(CliAction::Version),
            "migrate" => {
                args.remove(0);
                let mut action: Option<String> = None;
                let mut conf = None;
                let mut it = args.into_iter();
                while let Some(arg) = it.next() {
                    match arg.as_str() {
                        "--conf" | "-c" => {
                            conf = Some(PathBuf::from(it.next().ok_or("missing --conf value")?));
                        }
                        "--help" | "-h" => {
                            println!(
                                "usage: bl-mcp-gateway migrate [up|status] [--conf|-c FILE]\n\nSubcommands:\n  up      Apply all pending versioned database migrations (default)\n  status  Inspect applied/pending migration versions without mutating the database\n\nDatabase config is read from --conf (database / storage.database) or env vars (APISERVER_DB_* / GATEWAY_DB_*)."
                            );
                            std::process::exit(0);
                        }
                        "up" | "status" => {
                            if action.is_some() {
                                return Err(format!("unexpected extra migrate action: {arg}"));
                            }
                            action = Some(arg);
                        }
                        other => return Err(format!("unknown migrate arg: {other}")),
                    }
                }
                return Ok(CliAction::Migrate {
                    action: action.unwrap_or_else(|| "up".to_string()),
                    conf,
                });
            }
            "reload" => {
                args.remove(0);
                let mut conf = None;
                let mut pid = None;
                let mut it = args.into_iter();
                while let Some(flag) = it.next() {
                    match flag.as_str() {
                        "--conf" | "-c" => {
                            conf = Some(PathBuf::from(it.next().ok_or("missing --conf value")?))
                        }
                        "--pid" => pid = Some(PathBuf::from(it.next().ok_or("missing --pid value")?)),
                        other => return Err(format!("unknown reload arg: {other}")),
                    }
                }
                return Ok(CliAction::Reload { conf, pid });
            }
            "test" => {
                args.remove(0);
                let mut conf = None;
                let mut config_dir = None;
                let mut it = args.into_iter();
                while let Some(flag) = it.next() {
                    match flag.as_str() {
                        "--conf" | "-c" => {
                            conf = Some(PathBuf::from(it.next().ok_or("missing --conf value")?))
                        }
                        "--config-dir" => {
                            config_dir = Some(PathBuf::from(it.next().ok_or("missing --config-dir value")?))
                        }
                        other => return Err(format!("unknown test arg: {other}")),
                    }
                }
                return Ok(CliAction::Test { conf, config_dir });
            }
            "convert-openapi" => {
                args.remove(0);
                let mut input: Option<String> = None;
                let mut format = "yaml".to_string();
                let mut output: Option<PathBuf> = None;
                let mut name = String::new();
                let mut tenant = "default".to_string();
                let mut prefix = String::new();
                let mut it = args.into_iter();
                while let Some(arg) = it.next() {
                    match arg.as_str() {
                        "--format" | "-f" => format = it.next().ok_or("missing --format value")?,
                        "--output" | "-o" => {
                            output = Some(PathBuf::from(it.next().ok_or("missing --output value")?))
                        }
                        "--name" => name = it.next().ok_or("missing --name value")?,
                        "--tenant" => tenant = it.next().ok_or("missing --tenant value")?,
                        "--prefix" => prefix = it.next().ok_or("missing --prefix value")?,
                        "--help" | "-h" => {
                            println!(
                                "usage: bl-mcp-gateway convert-openapi <input|-> [--format|-f yaml|json] [--output|-o FILE] [--name NAME] [--tenant default] [--prefix PREFIX]"
                            );
                            std::process::exit(0);
                        }
                        s if s.starts_with('-') && s != "-" => {
                            return Err(format!("unknown convert-openapi arg: {s}"));
                        }
                        positional => {
                            if input.is_some() {
                                return Err(format!("unexpected extra positional arg: {positional}"));
                            }
                            input = Some(positional.to_string());
                        }
                    }
                }
                let input = input.ok_or("convert-openapi requires an input file path or '-' for stdin")?;
                return Ok(CliAction::ConvertOpenApi {
                    input,
                    format,
                    output,
                    name,
                    tenant,
                    prefix,
                });
            }
            "render-template" => {
                args.remove(0);
                let mut template: Option<String> = None;
                let mut response_body: Option<PathBuf> = None;
                let mut args_file: Option<PathBuf> = None;
                let mut config_file: Option<PathBuf> = None;
                let mut it = args.into_iter();
                while let Some(flag) = it.next() {
                    match flag.as_str() {
                        "--template" | "-template" | "-t" => {
                            template = Some(it.next().ok_or("missing --template value")?);
                        }
                        "--response-body" | "-response-body" => {
                            response_body =
                                Some(PathBuf::from(it.next().ok_or("missing --response-body value")?));
                        }
                        "--args" | "-args" => {
                            args_file = Some(PathBuf::from(it.next().ok_or("missing --args value")?));
                        }
                        "--config" | "-config" => {
                            config_file = Some(PathBuf::from(it.next().ok_or("missing --config value")?));
                        }
                        "--help" | "-h" => {
                            println!(
                                "usage: bl-mcp-gateway render-template --template <FILE_OR_STRING> [--response-body FILE] [--args FILE] [--config FILE]"
                            );
                            std::process::exit(0);
                        }
                        other => return Err(format!("unknown render-template arg: {other}")),
                    }
                }
                let template = template.ok_or("render-template requires --template <FILE_OR_STRING>")?;
                return Ok(CliAction::RenderTemplate {
                    template,
                    response_body,
                    args: args_file,
                    config: config_file,
                });
            }
            "mock-server" => {
                args.remove(0);
                let mut host = "0.0.0.0".to_string();
                let mut port: u16 = 5236;
                let mut it = args.into_iter();
                while let Some(flag) = it.next() {
                    match flag.as_str() {
                        "--host" => host = it.next().ok_or("missing --host value")?,
                        "--port" | "-p" => {
                            port = it
                                .next()
                                .ok_or("missing --port value")?
                                .parse()
                                .map_err(|_| "invalid --port")?;
                        }
                        "--help" | "-h" => {
                            println!("usage: bl-mcp-gateway mock-server [--host 0.0.0.0] [--port 5236]");
                            std::process::exit(0);
                        }
                        other => return Err(format!("unknown mock-server arg: {other}")),
                    }
                }
                return Ok(CliAction::MockServer { host, port });
            }
            _ => {}
        }
    }

    let dotenv = mcp_config::env::load_dotenv_map();
    let env_get = |k: &str| -> Option<String> {
        std::env::var(k)
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| dotenv.get(k).filter(|v| !v.is_empty()).cloned())
    };
    let env_bool = |k: &str| -> Option<bool> {
        env_get(k).map(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
    };

    let acl_allowlist: Vec<String> = env_get("INTERNAL_NETWORK_ALLOWLIST")
        .map(|s| {
            s.split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let mut opts = ServerOptions {
        host: env_get("HOST").unwrap_or_else(|| "0.0.0.0".into()),
        port: 0, // resolved below based on --port, --conf, env, and --mode default (5234 apiserver / 5235 gateway)
        config_dir: env_get("MCP_CONFIG_DIR").map(PathBuf::from),
        web_dir: env_get("MCP_WEB_DIR").map(PathBuf::from),
        admin_user: env_get("SUPER_ADMIN_USERNAME").unwrap_or_else(|| "admin".into()),
        admin_pass: env_get("SUPER_ADMIN_PASSWORD").unwrap_or_else(|| "admin".into()),
        jwt_secret: env_get("APISERVER_JWT_SECRET_KEY")
            .unwrap_or_else(|| "change-me-in-production-32-bytes!".into()),
        issuer: env_get("OAUTH2_ISSUER")
            .or_else(|| env_get("MCP_OAUTH_ISSUER"))
            .unwrap_or_else(|| "http://localhost:5235".into()),
        enable_acl: env_bool("INTERNAL_NETWORK_VALIDATION_ENABLED")
            .or_else(|| env_bool("MCP_ENABLE_ACL"))
            .unwrap_or(false),
        acl_allowlist,
        mode: RunMode::AllInOne,
        gateway_cfg: None,
        apiserver_cfg: None,
    };

    let mut conf_path: Option<PathBuf> = None;
    let mut port_override: Option<u16> = None;
    let mut pid_override: Option<PathBuf> = None;
    let mut mcp_refresh_interval: Option<String> = None;
    let mut mcp_cache_ttl: Option<String> = None;
    let mut skip_migrate = env_bool("SKIP_AUTO_MIGRATE").unwrap_or(false);
    let mut it = args.into_iter();
    while let Some(flag) = it.next() {
        let mut next_val = || it.next().ok_or_else(|| format!("{flag} requires a value"));
        match flag.as_str() {
            "--mode" => {
                opts.mode = match next_val()?.as_str() {
                    "allinone" => RunMode::AllInOne,
                    "gateway" => RunMode::Gateway,
                    "apiserver" => RunMode::ApiServer,
                    other => return Err(format!("unknown mode: {other}")),
                };
            }
            "--conf" => conf_path = Some(PathBuf::from(next_val()?)),
            "--pid" => pid_override = Some(PathBuf::from(next_val()?)),
            "--mcp-refresh-interval" => mcp_refresh_interval = Some(next_val()?),
            "--mcp-cache-ttl" => mcp_cache_ttl = Some(next_val()?),
            "--skip-migrate" => skip_migrate = true,
            "--host" => opts.host = next_val()?,
            "--port" | "-p" => port_override = Some(next_val()?.parse().map_err(|_| "invalid --port")?),
            "--config-dir" | "-c" => opts.config_dir = Some(PathBuf::from(next_val()?)),
            "--web-dir" => opts.web_dir = Some(PathBuf::from(next_val()?)),
            "--help" | "-h" => {
                println!(
                    "usage: bl-mcp-gateway [version | migrate [up|status] | reload | test | convert-openapi | render-template | mock-server] [--mode allinone|gateway|apiserver] [--conf FILE] [--skip-migrate] [--pid FILE] [--mcp-refresh-interval 120s] [--mcp-cache-ttl 5m] [--host 0.0.0.0] [--port 5235] [--config-dir DIR] [--web-dir DIR]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    let env_port = match opts.mode {
        RunMode::ApiServer => env_get("PORT").and_then(|p| p.parse().ok()),
        RunMode::Gateway | RunMode::AllInOne => env_get("PORT")
            .or_else(|| env_get("MCP_GATEWAY_PORT"))
            .and_then(|p| p.parse().ok()),
    };
    opts.port = port_override
        .or(env_port)
        .unwrap_or(if opts.mode == RunMode::ApiServer {
            5234
        } else {
            5235
        });

    Ok(CliAction::Run {
        opts: Box::new(opts),
        conf_path,
        port_override,
        pid_override,
        mcp_refresh_interval,
        mcp_cache_ttl,
        skip_migrate,
    })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    match parse_args()? {
        CliAction::Version => {
            println!("bl-mcp-gateway version {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        CliAction::Migrate { action, conf } => {
            let db_cfg = resolve_migrate_db_config(conf.as_deref())?;
            let db = connect_for_migration(&db_cfg).await?;
            let res = match action.as_str() {
                "status" => {
                    let entries = migration_status(&db).await?;
                    println!("Database: {} ({})", db_cfg.db_type, db_cfg.dbname);
                    for entry in &entries {
                        if entry.applied {
                            println!(
                                "[APPLIED] {}  ({})  {}",
                                entry.version,
                                entry.applied_at.as_deref().unwrap_or("-"),
                                entry.description
                            );
                        } else {
                            println!("[PENDING] {}  {}", entry.version, entry.description);
                        }
                    }
                    let applied_cnt = entries.iter().filter(|e| e.applied).count();
                    let pending_cnt = entries.len() - applied_cnt;
                    println!("Summary: {} applied, {} pending", applied_cnt, pending_cnt);
                    Ok(())
                }
                "up" => {
                    let report = run_migrations(&db).await?;
                    for v in &report.applied {
                        println!("Applied migration: {v}");
                    }
                    println!(
                        "Migration complete (db_type={}, applied={}, skipped={})",
                        db_cfg.db_type,
                        report.applied.len(),
                        report.skipped.len()
                    );
                    Ok(())
                }
                other => Err(format!("unknown migrate action: {other}").into()),
            };
            let _ = db.close().await;
            res
        }
        CliAction::Reload { conf, pid } => {
            let pid_file = if let Some(p) = pid {
                p
            } else if let Some(c) = conf {
                let raw = std::fs::read_to_string(c)?;
                let gw = GatewayAppConfig::from_yaml_with_env(&raw)?;
                PathBuf::from(if gw.pid.is_empty() {
                    "/var/run/mcp-gateway.pid".to_string()
                } else {
                    gw.pid
                })
            } else {
                PathBuf::from("/var/run/mcp-gateway.pid")
            };
            let raw_pid = std::fs::read_to_string(&pid_file)?;
            let pid_num = raw_pid.trim();
            let status = std::process::Command::new("kill")
                .args(["-HUP", pid_num])
                .status()?;
            if !status.success() {
                return Err(format!("failed sending SIGHUP to pid {pid_num}").into());
            }
            println!("Reload signal sent to PID {pid_num}");
            Ok(())
        }
        CliAction::Test { conf, config_dir } => {
            let gw_cfg = if let Some(c) = conf {
                let raw = std::fs::read_to_string(c)?;
                Some(GatewayAppConfig::from_yaml_with_env(&raw)?)
            } else {
                None
            };
            let store =
                build_config_store(gw_cfg.as_ref().map(|c| &c.storage), config_dir.as_deref()).await?;
            let cfgs = store.list(None).await?;
            validate_mcp_configs(&cfgs)?;
            println!(
                "Configuration test is successful ({} configs validated)",
                cfgs.len()
            );
            Ok(())
        }
        CliAction::ConvertOpenApi {
            input,
            format,
            output,
            name,
            tenant,
            prefix,
        } => {
            let raw = if input == "-" {
                let mut buf = String::new();
                std::io::stdin().read_to_string(&mut buf)?;
                buf
            } else {
                std::fs::read_to_string(&input)?
            };
            let cfg = import_openapi_spec(&raw, &name, &tenant, &prefix)?;
            let rendered = match format.to_ascii_lowercase().as_str() {
                "yaml" | "yml" => serde_yaml::to_string(&cfg)?,
                "json" => serde_json::to_string_pretty(&cfg)?,
                other => return Err(format!("unsupported output format: {other}").into()),
            };
            if let Some(out_path) = output {
                std::fs::write(&out_path, rendered)?;
            } else {
                print!("{rendered}");
            }
            Ok(())
        }
        CliAction::RenderTemplate {
            template,
            response_body,
            args,
            config,
        } => {
            let tmpl_text = if Path::new(&template).is_file() {
                std::fs::read_to_string(&template)?
            } else {
                template
            };
            let mut ctx = TemplateContext::new();
            if let Some(resp_path) = response_body {
                let raw = std::fs::read_to_string(&resp_path)?;
                ctx.response.body = raw.clone();
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    ctx.response.data = preprocess_response_data(val);
                }
            }
            if let Some(args_path) = args {
                let raw = std::fs::read_to_string(&args_path)?;
                let val: Value = serde_json::from_str(&raw)?;
                if let Some(obj) = val.as_object() {
                    ctx.args = obj.clone();
                } else {
                    return Err("--args file must contain a JSON object".into());
                }
            }
            if let Some(cfg_path) = config {
                let raw = std::fs::read_to_string(&cfg_path)?;
                let val: Value = serde_json::from_str(&raw)?;
                if let Some(obj) = val.as_object() {
                    let mut map = BTreeMap::new();
                    for (k, v) in obj {
                        let s = match v {
                            Value::String(s) => s.clone(),
                            other => other.to_string(),
                        };
                        map.insert(k.clone(), s);
                    }
                    ctx.config = map;
                } else {
                    return Err("--config file must contain a JSON object".into());
                }
            }
            let rendered = render_template(&tmpl_text, &ctx)?;
            print!("{rendered}");
            Ok(())
        }
        CliAction::MockServer { host, port } => {
            let _telemetry = init_telemetry_from_config(&Default::default(), &TracingConfig::default());
            let app = mock_server_router();
            let addr = format!("{host}:{port}");
            let listener = TcpListener::bind(&addr).await?;
            tracing::info!(%addr, "bl-mcp-gateway mock-server listening");
            axum::serve(listener, app)
                .with_graceful_shutdown(shutdown())
                .await?;
            Ok(())
        }
        CliAction::Run {
            mut opts,
            conf_path,
            port_override,
            pid_override,
            mcp_refresh_interval,
            mcp_cache_ttl,
            skip_migrate,
        } => {
            if let Some(cp) = conf_path {
                let raw = std::fs::read_to_string(&cp)?;
                match opts.mode {
                    RunMode::ApiServer => {
                        let ac = ApiServerAppConfig::from_yaml_with_env(&raw)?;
                        if port_override.is_none() && ac.port != 0 {
                            opts.port = ac.port;
                        }
                        opts.apiserver_cfg = Some(ac);
                    }
                    RunMode::Gateway => {
                        let gw = GatewayAppConfig::from_yaml_with_env(&raw)?;
                        if port_override.is_none() && gw.port != 0 {
                            opts.port = gw.port;
                        }
                        opts.gateway_cfg = Some(gw);
                    }
                    RunMode::AllInOne => {
                        let gw = GatewayAppConfig::from_yaml_with_env(&raw)?;
                        let ac = ApiServerAppConfig::from_yaml_with_env(&raw)?;
                        if port_override.is_none() && gw.port != 0 {
                            opts.port = gw.port;
                        }
                        opts.gateway_cfg = Some(gw);
                        opts.apiserver_cfg = Some(ac);
                    }
                }
            }

            if mcp_refresh_interval.is_some() || mcp_cache_ttl.is_some() {
                let ac = opts.apiserver_cfg.get_or_insert_with(ApiServerAppConfig::default);
                if let Some(ri) = mcp_refresh_interval {
                    ac.mcp.capabilities_refresh_interval = ri;
                }
                if let Some(ttl) = mcp_cache_ttl {
                    ac.mcp.capabilities_cache_ttl = ttl;
                }
            }

            if skip_migrate {
                if let Some(gw) = &mut opts.gateway_cfg {
                    gw.storage.database.auto_migrate = Some(false);
                }
                if let Some(ac) = &mut opts.apiserver_cfg {
                    ac.database.auto_migrate = Some(false);
                    ac.storage.database.auto_migrate = Some(false);
                }
            }

            let logger_cfg = opts
                .gateway_cfg
                .as_ref()
                .map(|c| c.logger.clone())
                .or_else(|| opts.apiserver_cfg.as_ref().map(|c| c.logger.clone()))
                .unwrap_or_default();
            let tracing_cfg = opts
                .gateway_cfg
                .as_ref()
                .map(|c| c.tracing.clone())
                .unwrap_or_else(TracingConfig::default);
            let _telemetry = init_telemetry_from_config(&logger_cfg, &tracing_cfg);

            let active_pid_path = pid_override.or_else(|| {
                opts.gateway_cfg
                    .as_ref()
                    .map(|c| c.pid.as_str())
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from)
            });
            if let Some(ref pid_path) = active_pid_path {
                if let Some(parent) = pid_path.parent()
                    && !parent.as_os_str().is_empty()
                    && let Err(e) = tokio::fs::create_dir_all(parent).await
                {
                    tracing::warn!(pid_dir = %parent.display(), error = %e, "failed to create pid directory");
                }
                if let Err(e) = tokio::fs::write(pid_path, std::process::id().to_string()).await {
                    tracing::warn!(pid_path = %pid_path.display(), error = %e, "failed to write pid file");
                }
            }

            let (app, _hot, stdio_pool) = build_app_with_stdio(&opts).await?;
            let addr = format!("{}:{}", opts.host, opts.port);
            let listener = TcpListener::bind(&addr).await?;
            // Disable Nagle's algorithm to avoid ~40ms delayed ACK on SSE and JSON-RPC small packets.
            let listener = axum::serve::ListenerExt::tap_io(listener, |tcp| {
                if let Err(e) = tcp.set_nodelay(true) {
                    tracing::debug!(error = %e, "failed to set TCP_NODELAY on accepted socket");
                }
            });

            tracing::info!(%addr, mode = ?opts.mode, "bl-mcp-gateway listening");
            axum::serve(listener, app)
                .with_graceful_shutdown(shutdown())
                .await?;
            stdio_pool.shutdown_all().await;
            if let Some(ref pid_path) = active_pid_path
                && let Err(e) = tokio::fs::remove_file(pid_path).await
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::debug!(pid_path = %pid_path.display(), error = %e, "failed to remove pid file on shutdown");
            }
            Ok(())
        }
    }
}

fn resolve_migrate_db_config(
    conf: Option<&Path>,
) -> Result<DatabaseConfig, Box<dyn std::error::Error + Send + Sync>> {
    if let Some(cp) = conf {
        let raw = std::fs::read_to_string(cp)?;
        if let Ok(ac) = ApiServerAppConfig::from_yaml_with_env(&raw) {
            if !ac.database.db_type.is_empty() {
                return Ok(ac.database);
            }
            if !ac.storage.database.db_type.is_empty() {
                return Ok(ac.storage.database);
            }
        }
        if let Ok(gw) = GatewayAppConfig::from_yaml_with_env(&raw)
            && !gw.storage.database.db_type.is_empty()
        {
            return Ok(gw.storage.database);
        }
        return Err(format!(
            "no database configuration found in {} (expected `database.type` or `storage.database.type`)",
            cp.display()
        )
        .into());
    }

    let dotenv = mcp_config::env::load_dotenv_map();
    let env_get = |k: &str| -> Option<String> {
        std::env::var(k)
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| dotenv.get(k).filter(|v| !v.is_empty()).cloned())
    };
    let use_apiserver = env_get("APISERVER_DB_TYPE").is_some() || env_get("APISERVER_DB_NAME").is_some();
    let p = if use_apiserver {
        "APISERVER_DB"
    } else {
        "GATEWAY_DB"
    };
    let db_type = env_get(&format!("{p}_TYPE")).unwrap_or_else(|| "sqlite".to_string());
    let host = env_get(&format!("{p}_HOST")).unwrap_or_else(|| "localhost".to_string());
    let port = env_get(&format!("{p}_PORT"))
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(0);
    let user = env_get(&format!("{p}_USER")).unwrap_or_default();
    let password = env_get(&format!("{p}_PASSWORD")).unwrap_or_default();
    let dbname = env_get(&format!("{p}_NAME")).unwrap_or_else(|| "./unla.db".to_string());
    let sslmode = env_get(&format!("{p}_SSL_MODE"))
        .or_else(|| env_get(&format!("{p}_SSLMODE")))
        .unwrap_or_else(|| "disable".to_string());

    Ok(DatabaseConfig {
        db_type,
        host,
        port,
        user,
        password,
        dbname,
        sslmode,
        auto_migrate: Some(true),
    })
}

async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    let _ = s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

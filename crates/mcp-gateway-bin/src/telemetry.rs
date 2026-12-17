use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, FixedOffset, Local, Utc};
use flate2::Compression;
use flate2::write::GzEncoder;
use mcp_config::app::{LoggerConfig, TracingConfig};
use opentelemetry::trace::{TraceContextExt as _, TracerProvider as _};
use opentelemetry_otlp::{WithExportConfig, WithHttpConfig, WithTonicConfig};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::{RandomIdGenerator, Sampler, SdkTracerProvider};
use serde_json::{Map, Value};
use tracing::field::{Field, Visit};
use tracing::{Event, Subscriber};
use tracing_opentelemetry::OpenTelemetrySpanExt as _;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields, FormattedFields, MakeWriter};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;

pub struct TelemetryGuard {
    provider: Option<SdkTracerProvider>,
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        if let Some(p) = self.provider.take() {
            let _ = p.shutdown();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogTimezone {
    #[default]
    Utc,
    Local,
    Fixed(FixedOffset),
}

impl LogTimezone {
    pub fn parse(spec: &str) -> Self {
        let s = spec.trim();
        if s.is_empty()
            || s.eq_ignore_ascii_case("utc")
            || s.eq_ignore_ascii_case("etc/utc")
            || s.eq_ignore_ascii_case("gmt")
            || s.eq_ignore_ascii_case("z")
        {
            return Self::Utc;
        }
        if s.eq_ignore_ascii_case("local") {
            return Self::Local;
        }
        // Numeric offset formats: "+08:00", "-05:00", "+0800", "+08"
        if let Some(offset) = parse_fixed_offset(s) {
            return Self::Fixed(offset);
        }
        // Common IANA zone names used in Unla deployments
        let secs = match s {
            "Asia/Shanghai" | "Asia/Chongqing" | "Asia/Hong_Kong" | "Asia/Singapore" | "Asia/Taipei"
            | "PRC" => Some(8 * 3600),
            "Asia/Tokyo" | "Asia/Seoul" => Some(9 * 3600),
            "Asia/Kolkata" | "Asia/Calcutta" => Some(5 * 3600 + 1800),
            "Asia/Dubai" => Some(4 * 3600),
            "Europe/London" => Some(0),
            "Europe/Paris" | "Europe/Berlin" | "Europe/Madrid" | "Europe/Rome" => Some(3600),
            "America/New_York" => Some(-5 * 3600),
            "America/Chicago" => Some(-6 * 3600),
            "America/Denver" => Some(-7 * 3600),
            "America/Los_Angeles" => Some(-8 * 3600),
            "Australia/Sydney" => Some(10 * 3600),
            _ => None,
        };
        if let Some(s) = secs
            && let Some(off) = FixedOffset::east_opt(s)
        {
            return Self::Fixed(off);
        }
        Self::Utc
    }
}

fn parse_fixed_offset(s: &str) -> Option<FixedOffset> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let sign = match bytes[0] {
        b'+' => 1i32,
        b'-' => -1i32,
        _ => return None,
    };
    let rest = &s[1..];
    let (h, m) = if let Some((hh, mm)) = rest.split_once(':') {
        (hh.parse::<i32>().ok()?, mm.parse::<i32>().ok()?)
    } else if rest.len() == 4 {
        (rest[..2].parse::<i32>().ok()?, rest[2..].parse::<i32>().ok()?)
    } else if rest.len() <= 2 {
        (rest.parse::<i32>().ok()?, 0)
    } else {
        return None;
    };
    if h > 23 || m > 59 {
        return None;
    }
    FixedOffset::east_opt(sign * (h * 3600 + m * 60))
}

/// Convert a Go `time.Format` layout string (e.g. `"2006-01-02 15:04:05"`) into a chrono `strftime`
/// format string. Returns `None` for empty or standard RFC3339 layouts.
pub fn go_time_format_to_chrono(go_fmt: &str) -> Option<String> {
    let f = go_fmt.trim();
    if f.is_empty() || f.eq_ignore_ascii_case("rfc3339") || f == "2006-01-02T15:04:05Z07:00" {
        return None;
    }
    if f.contains('%') {
        return Some(f.to_string());
    }
    // Longest-token-first replacement of Go's reference timestamp `Mon Jan 2 15:04:05 MST 2006`.
    let tokens = [
        ("2006", "%Y"),
        ("January", "%B"),
        ("Jan", "%b"),
        ("Monday", "%A"),
        ("Mon", "%a"),
        (".000000000", "%.9f"),
        (".000000", "%.6f"),
        (".000", "%.3f"),
        ("Z07:00", "%:z"),
        ("-07:00", "%:z"),
        ("-0700", "%z"),
        ("MST", "%Z"),
        ("15", "%H"),
        ("03", "%I"),
        ("04", "%M"),
        ("05", "%S"),
        ("01", "%m"),
        ("02", "%d"),
        ("06", "%y"),
        ("PM", "%p"),
        ("pm", "%P"),
    ];
    let mut out = String::with_capacity(f.len() + 8);
    let mut rest = f;
    while !rest.is_empty() {
        if let Some((go_tok, chrono_tok)) = tokens.iter().find(|(go_tok, _)| rest.starts_with(go_tok)) {
            out.push_str(chrono_tok);
            rest = &rest[go_tok.len()..];
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        } else {
            break;
        }
    }
    Some(out)
}

pub fn format_log_timestamp(now: DateTime<Utc>, tz: LogTimezone, chrono_fmt: Option<&str>) -> String {
    match (tz, chrono_fmt) {
        (LogTimezone::Utc, None) => now.to_rfc3339(),
        (LogTimezone::Utc, Some(fmt)) => now.format(fmt).to_string(),
        (LogTimezone::Local, None) => now.with_timezone(&Local).to_rfc3339(),
        (LogTimezone::Local, Some(fmt)) => now.with_timezone(&Local).format(fmt).to_string(),
        (LogTimezone::Fixed(off), None) => now.with_timezone(&off).to_rfc3339(),
        (LogTimezone::Fixed(off), Some(fmt)) => now.with_timezone(&off).format(fmt).to_string(),
    }
}

/// Strict JSON-line `FormatEvent` matching Unla's zap JSON encoder keys
/// (`time`, `level`, `logger`, `msg`, `trace_id`, plus structured event fields),
/// honoring `logger.time_zone` and `logger.time_format`.
#[derive(Default, Clone)]
pub struct JsonEventFormatter {
    time_zone: LogTimezone,
    chrono_format: Option<String>,
}

impl JsonEventFormatter {
    pub fn new(time_zone: &str, time_format: &str) -> Self {
        Self {
            time_zone: LogTimezone::parse(time_zone),
            chrono_format: go_time_format_to_chrono(time_format),
        }
    }

    pub fn from_config(cfg: &LoggerConfig) -> Self {
        Self::new(&cfg.time_zone, &cfg.time_format)
    }
}

struct JsonFieldVisitor {
    message: Option<String>,
    fields: BTreeMap<String, Value>,
}

impl JsonFieldVisitor {
    fn new() -> Self {
        Self {
            message: None,
            fields: BTreeMap::new(),
        }
    }
}

impl Visit for JsonFieldVisitor {
    fn record_i64(&mut self, field: &Field, value: i64) {
        self.fields.insert(field.name().to_string(), Value::from(value));
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        self.fields.insert(field.name().to_string(), Value::from(value));
    }

    fn record_f64(&mut self, field: &Field, value: f64) {
        if let Some(n) = serde_json::Number::from_f64(value) {
            self.fields.insert(field.name().to_string(), Value::Number(n));
        }
    }

    fn record_bool(&mut self, field: &Field, value: bool) {
        self.fields.insert(field.name().to_string(), Value::Bool(value));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = Some(value.to_string());
        } else {
            self.fields
                .insert(field.name().to_string(), Value::String(value.to_string()));
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let rendered = format!("{value:?}");
        if field.name() == "message" {
            self.message = Some(rendered);
        } else {
            self.fields
                .insert(field.name().to_string(), Value::String(rendered));
        }
    }
}

impl<S, N> FormatEvent<S, N> for JsonEventFormatter
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let meta = event.metadata();
        let mut visitor = JsonFieldVisitor::new();
        event.record(&mut visitor);

        let mut obj = Map::new();
        obj.insert(
            "time".into(),
            Value::String(format_log_timestamp(
                Utc::now(),
                self.time_zone,
                self.chrono_format.as_deref(),
            )),
        );
        obj.insert(
            "level".into(),
            Value::String(meta.level().as_str().to_ascii_lowercase()),
        );
        obj.insert("logger".into(), Value::String(meta.target().to_string()));
        if let Some(msg) = visitor.message {
            obj.insert("msg".into(), Value::String(msg));
        }
        for (k, v) in visitor.fields {
            obj.insert(k, v);
        }

        // Propagate active OpenTelemetry or span-recorded `trace_id` into JSON logs.
        if !obj.contains_key("trace_id") {
            let otel_ctx = tracing::Span::current().context();
            let sc = otel_ctx.span().span_context().clone();
            if sc.is_valid() {
                obj.insert("trace_id".into(), Value::String(sc.trace_id().to_string()));
            } else if let Some(scope) = ctx.event_scope() {
                for span in scope.from_root() {
                    if let Some(fields) = span.extensions().get::<FormattedFields<N>>()
                        && let Some(tid) = extract_trace_id_from_fields(&fields.fields)
                    {
                        obj.insert("trace_id".into(), Value::String(tid));
                        break;
                    }
                }
            }
        }

        let line = serde_json::to_string(&Value::Object(obj)).unwrap_or_else(|_| "{}".into());
        writeln!(writer, "{line}")
    }
}

fn extract_trace_id_from_fields(raw: &str) -> Option<String> {
    let idx = raw.find("trace_id=")?;
    let rest = &raw[idx + "trace_id=".len()..];
    let val = if let Some(quoted) = rest.strip_prefix('"') {
        quoted.split('"').next().unwrap_or("")
    } else {
        rest.split_whitespace().next().unwrap_or("")
    };
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

struct RotatingFileInner {
    path: PathBuf,
    max_bytes: u64,
    max_backups: usize,
    max_age_days: u64,
    compress: bool,
    written: u64,
    file: File,
}

impl RotatingFileInner {
    fn open(
        path: &Path,
        max_bytes: u64,
        max_backups: usize,
        max_age_days: u64,
        compress: bool,
    ) -> io::Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let written = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(Self {
            path: path.to_path_buf(),
            max_bytes,
            max_backups,
            max_age_days,
            compress,
            written,
            file,
        })
    }

    fn rotate(&mut self) -> io::Result<()> {
        self.file.flush()?;
        if self.max_backups > 0 {
            let oldest = backup_path(&self.path, self.max_backups, self.compress);
            if let Err(err) = fs::remove_file(&oldest)
                && err.kind() != io::ErrorKind::NotFound
            {
                tracing::warn!(path = %oldest.display(), error = %err, "failed to remove oldest log backup");
            }
            for i in (1..self.max_backups).rev() {
                let src = backup_path(&self.path, i, self.compress);
                let dst = backup_path(&self.path, i + 1, self.compress);
                if src.exists()
                    && let Err(err) = fs::rename(&src, &dst)
                {
                    tracing::warn!(from = %src.display(), to = %dst.display(), error = %err, "failed to rotate log backup");
                }
            }
            if self.path.exists() {
                if self.compress {
                    let dst = backup_path(&self.path, 1, true);
                    let raw = fs::read(&self.path)?;
                    let out_file = File::create(&dst)?;
                    let mut enc = GzEncoder::new(out_file, Compression::default());
                    enc.write_all(&raw)?;
                    enc.finish()?;
                    fs::remove_file(&self.path)?;
                } else {
                    fs::rename(&self.path, backup_path(&self.path, 1, false))?;
                }
            }
        }
        if self.max_age_days > 0 {
            let max_age = Duration::from_secs(self.max_age_days.saturating_mul(86_400));
            let now = SystemTime::now();
            for i in 1..=self.max_backups {
                let p = backup_path(&self.path, i, self.compress);
                if let Ok(meta) = fs::metadata(&p)
                    && let Ok(modified) = meta.modified()
                    && let Ok(age) = now.duration_since(modified)
                    && age > max_age
                    && let Err(err) = fs::remove_file(&p)
                {
                    tracing::warn!(path = %p.display(), error = %err, "failed to remove expired log backup");
                }
            }
        }
        self.file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.path)?;
        self.written = 0;
        Ok(())
    }
}

fn backup_path(base: &Path, idx: usize, compress: bool) -> PathBuf {
    let mut s = base.as_os_str().to_os_string();
    if compress {
        s.push(format!(".{idx}.gz"));
    } else {
        s.push(format!(".{idx}"));
    }
    PathBuf::from(s)
}

/// Thread-safe size-rotating file writer matching Unla's `lumberjack` logger config
/// (`output: file`, `file_path`, `max_size`, `max_backups`, `max_age`, `compress`).
#[derive(Clone)]
pub struct RotatingFileWriter {
    inner: Arc<Mutex<RotatingFileInner>>,
}

impl RotatingFileWriter {
    pub fn open(path: impl AsRef<Path>, max_bytes: u64, max_backups: usize) -> io::Result<Self> {
        Self::open_with_options(path, max_bytes, max_backups, 0, false)
    }

    pub fn open_with_options(
        path: impl AsRef<Path>,
        max_bytes: u64,
        max_backups: usize,
        max_age_days: u64,
        compress: bool,
    ) -> io::Result<Self> {
        let max_bytes = if max_bytes == 0 {
            100 * 1024 * 1024
        } else {
            max_bytes
        };
        let inner = RotatingFileInner::open(path.as_ref(), max_bytes, max_backups, max_age_days, compress)?;
        Ok(Self {
            inner: Arc::new(Mutex::new(inner)),
        })
    }
}

impl Write for RotatingFileWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| io::Error::other("rotating log lock poisoned"))?;
        if guard.written > 0 && guard.written + buf.len() as u64 > guard.max_bytes {
            guard.rotate()?;
        }
        let n = guard.file.write(buf)?;
        guard.written += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| io::Error::other("rotating log lock poisoned"))?;
        guard.file.flush()
    }
}

impl<'a> MakeWriter<'a> for RotatingFileWriter {
    type Writer = RotatingFileWriter;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

pub fn init_telemetry(level: &str, format: &str, tracing_cfg: &TracingConfig) -> TelemetryGuard {
    let logger_cfg = LoggerConfig {
        level: level.to_string(),
        format: format.to_string(),
        output: "stdout".into(),
        ..Default::default()
    };
    init_telemetry_from_config(&logger_cfg, tracing_cfg)
}

pub fn init_telemetry_from_config(logger_cfg: &LoggerConfig, tracing_cfg: &TracingConfig) -> TelemetryGuard {
    // Register W3C TraceContext propagator globally so inbound `traceparent` extraction
    // and outbound HTTP injection work identically to Unla's OpenTelemetry setup.
    opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        let lvl = if logger_cfg.level.is_empty() {
            "info"
        } else {
            logger_cfg.level.as_str()
        };
        EnvFilter::new(lvl)
    });

    let provider = build_otel_provider(tracing_cfg);
    let is_json = logger_cfg.format.eq_ignore_ascii_case("json");
    let json_fmt = JsonEventFormatter::from_config(logger_cfg);
    let use_file = logger_cfg.output.eq_ignore_ascii_case("file") && !logger_cfg.file_path.trim().is_empty();

    if use_file {
        let max_bytes = if logger_cfg.max_size == 0 {
            100 * 1024 * 1024
        } else {
            logger_cfg.max_size * 1024 * 1024
        };
        let max_backups = if logger_cfg.max_backups == 0 {
            3
        } else {
            logger_cfg.max_backups as usize
        };
        if let Ok(writer) = RotatingFileWriter::open_with_options(
            &logger_cfg.file_path,
            max_bytes,
            max_backups,
            logger_cfg.max_age,
            logger_cfg.compress,
        ) {
            if is_json {
                let otel_layer = provider
                    .as_ref()
                    .map(|p| tracing_opentelemetry::layer().with_tracer(p.tracer("bl-mcp-gateway")));
                let _ = tracing_subscriber::registry()
                    .with(filter)
                    .with(
                        tracing_subscriber::fmt::layer()
                            .with_ansi(false)
                            .with_writer(writer)
                            .event_format(json_fmt),
                    )
                    .with(otel_layer)
                    .try_init();
            } else {
                let otel_layer = provider
                    .as_ref()
                    .map(|p| tracing_opentelemetry::layer().with_tracer(p.tracer("bl-mcp-gateway")));
                let _ = tracing_subscriber::registry()
                    .with(filter)
                    .with(
                        tracing_subscriber::fmt::layer()
                            .with_ansi(false)
                            .with_writer(writer),
                    )
                    .with(otel_layer)
                    .try_init();
            }
            return TelemetryGuard { provider };
        }
    }

    if is_json {
        let otel_layer = provider
            .as_ref()
            .map(|p| tracing_opentelemetry::layer().with_tracer(p.tracer("bl-mcp-gateway")));
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(
                tracing_subscriber::fmt::layer()
                    .with_ansi(false)
                    .event_format(json_fmt),
            )
            .with(otel_layer)
            .try_init();
    } else {
        let otel_layer = provider
            .as_ref()
            .map(|p| tracing_opentelemetry::layer().with_tracer(p.tracer("bl-mcp-gateway")));
        let _ = tracing_subscriber::registry()
            .with(filter)
            .with(tracing_subscriber::fmt::layer().with_ansi(logger_cfg.color))
            .with(otel_layer)
            .try_init();
    }

    TelemetryGuard { provider }
}

fn normalize_otlp_endpoint(endpoint: &str, insecure: bool) -> String {
    let ep = endpoint.trim();
    if ep.starts_with("http://") || ep.starts_with("https://") {
        ep.to_string()
    } else if insecure {
        format!("http://{ep}")
    } else {
        format!("https://{ep}")
    }
}

fn build_otel_provider(tracing_cfg: &TracingConfig) -> Option<SdkTracerProvider> {
    if !tracing_cfg.enabled || tracing_cfg.endpoint.is_empty() {
        return None;
    }
    let service_name = if tracing_cfg.service_name.is_empty() {
        "bl-mcp-gateway".to_string()
    } else {
        tracing_cfg.service_name.clone()
    };
    let sampler = if tracing_cfg.sampler_rate <= 0.0 {
        Sampler::AlwaysOff
    } else if tracing_cfg.sampler_rate >= 1.0 {
        Sampler::AlwaysOn
    } else {
        Sampler::TraceIdRatioBased(tracing_cfg.sampler_rate)
    };
    let endpoint = normalize_otlp_endpoint(&tracing_cfg.endpoint, tracing_cfg.insecure);
    let exporter_res = if tracing_cfg.protocol.eq_ignore_ascii_case("http") {
        let mut builder = opentelemetry_otlp::SpanExporter::builder()
            .with_http()
            .with_endpoint(&endpoint);
        if !tracing_cfg.headers.is_empty() {
            let hdrs: std::collections::HashMap<String, String> = tracing_cfg
                .headers
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            builder = builder.with_headers(hdrs);
        }
        builder.build()
    } else {
        let mut builder = opentelemetry_otlp::SpanExporter::builder()
            .with_tonic()
            .with_endpoint(&endpoint);
        if !tracing_cfg.headers.is_empty() {
            let mut hmap = http::HeaderMap::new();
            for (k, v) in &tracing_cfg.headers {
                if let (Ok(hn), Ok(hv)) = (
                    http::header::HeaderName::from_bytes(k.as_bytes()),
                    http::header::HeaderValue::from_str(v),
                ) {
                    hmap.insert(hn, hv);
                }
            }
            let meta = opentelemetry_otlp::tonic_types::metadata::MetadataMap::from_headers(hmap);
            builder = builder.with_metadata(meta);
        }
        builder.build()
    };

    match exporter_res {
        Ok(exporter) => {
            let mut res_builder = Resource::builder().with_service_name(service_name);
            if !tracing_cfg.environment.is_empty() {
                res_builder = res_builder.with_attribute(opentelemetry::KeyValue::new(
                    "deployment.environment",
                    tracing_cfg.environment.clone(),
                ));
            }
            Some(
                SdkTracerProvider::builder()
                    .with_batch_exporter(exporter)
                    .with_sampler(sampler)
                    .with_id_generator(RandomIdGenerator::default())
                    .with_resource(res_builder.build())
                    .build(),
            )
        }
        Err(e) => {
            eprintln!("warning: failed initializing otlp exporter: {e}");
            None
        }
    }
}

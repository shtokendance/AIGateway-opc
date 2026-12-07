use std::sync::Arc;

use prometheus::{
    Encoder, GaugeVec, HistogramOpts, HistogramVec, IntCounterVec, IntGauge, Opts, Registry, TextEncoder,
};

/// Prometheus metrics registry aligned with `unla/pkg/metrics/metrics.go`.
#[derive(Clone)]
pub struct GatewayMetrics {
    registry: Arc<Registry>,
    pub http_requests_total: IntCounterVec,
    pub http_request_duration_seconds: HistogramVec,
    pub http_requests_inflight: GaugeVec,
    pub mcp_requests_total: IntCounterVec,
    pub mcp_request_duration_seconds: HistogramVec,
    pub mcp_requests_inflight: GaugeVec,
    pub tool_execution_total: IntCounterVec,
    pub tool_execution_duration_seconds: HistogramVec,
    pub tool_execution_inflight_requests: GaugeVec,
    pub active_sessions: IntGauge,
}

impl Default for GatewayMetrics {
    fn default() -> Self {
        Self::new("mcp_gateway", None)
    }
}

impl GatewayMetrics {
    pub fn new(namespace: &str, buckets: Option<Vec<f64>>) -> Self {
        let ns = if namespace.is_empty() { "mcp_gateway" } else { namespace };
        let registry = Registry::new();
        let make_hist = |name: &str, help: &str| {
            let mut opts = HistogramOpts::new(name, help).namespace(ns);
            if let Some(ref b) = buckets
                && !b.is_empty()
            {
                opts = opts.buckets(b.clone());
            }
            opts
        };

        let http_requests_total = IntCounterVec::new(
            Opts::new("http_requests_total", "Total HTTP requests handled by MCP gateway").namespace(ns),
            &["method", "route", "status"],
        )
        .expect("http_requests_total metric");
        let http_request_duration_seconds = HistogramVec::new(
            make_hist("http_request_duration_seconds", "HTTP request latency in seconds"),
            &["method", "route", "status"],
        )
        .expect("http_request_duration_seconds metric");
        let http_requests_inflight = GaugeVec::new(
            Opts::new("http_requests_inflight", "In-flight HTTP requests").namespace(ns),
            &["route"],
        )
        .expect("http_requests_inflight metric");

        let mcp_requests_total = IntCounterVec::new(
            Opts::new("mcp_requests_total", "Total MCP JSON-RPC requests").namespace(ns),
            &["method"],
        )
        .expect("mcp_requests_total metric");
        let mcp_request_duration_seconds = HistogramVec::new(
            make_hist("mcp_request_duration_seconds", "MCP JSON-RPC request latency in seconds"),
            &["method"],
        )
        .expect("mcp_request_duration_seconds metric");
        let mcp_requests_inflight = GaugeVec::new(
            Opts::new("mcp_requests_inflight", "In-flight MCP JSON-RPC requests").namespace(ns),
            &["method"],
        )
        .expect("mcp_requests_inflight metric");

        let tool_execution_total = IntCounterVec::new(
            Opts::new("tool_execution_total", "Total MCP tool executions").namespace(ns),
            &["tool_name", "status"],
        )
        .expect("tool_execution_total metric");
        let tool_execution_duration_seconds = HistogramVec::new(
            make_hist("tool_execution_duration_seconds", "MCP tool execution latency in seconds"),
            &["tool_name", "status"],
        )
        .expect("tool_execution_duration_seconds metric");
        let tool_execution_inflight_requests = GaugeVec::new(
            Opts::new("tool_execution_inflight_requests", "In-flight MCP tool executions").namespace(ns),
            &["tool_name"],
        )
        .expect("tool_execution_inflight_requests metric");

        let active_sessions =
            IntGauge::with_opts(Opts::new("active_sessions", "Number of active MCP sessions").namespace(ns))
                .expect("active_sessions metric");

        let _ = registry.register(Box::new(http_requests_total.clone()));
        let _ = registry.register(Box::new(http_request_duration_seconds.clone()));
        let _ = registry.register(Box::new(http_requests_inflight.clone()));
        let _ = registry.register(Box::new(mcp_requests_total.clone()));
        let _ = registry.register(Box::new(mcp_request_duration_seconds.clone()));
        let _ = registry.register(Box::new(mcp_requests_inflight.clone()));
        let _ = registry.register(Box::new(tool_execution_total.clone()));
        let _ = registry.register(Box::new(tool_execution_duration_seconds.clone()));
        let _ = registry.register(Box::new(tool_execution_inflight_requests.clone()));
        let _ = registry.register(Box::new(active_sessions.clone()));

        Self {
            registry: Arc::new(registry),
            http_requests_total,
            http_request_duration_seconds,
            http_requests_inflight,
            mcp_requests_total,
            mcp_request_duration_seconds,
            mcp_requests_inflight,
            tool_execution_total,
            tool_execution_duration_seconds,
            tool_execution_inflight_requests,
            active_sessions,
        }
    }

    pub fn render_text(&self) -> String {
        let encoder = TextEncoder::new();
        let metric_families = self.registry.gather();
        let mut buf = Vec::new();
        let _ = encoder.encode(&metric_families, &mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    }
}

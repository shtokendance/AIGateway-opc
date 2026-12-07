use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::{OnceLock, RwLock};

use axum::http::HeaderMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    Zh,
}

static RUNTIME_OVERRIDES: OnceLock<RwLock<HashMap<(Lang, String), String>>> = OnceLock::new();

fn overrides() -> &'static RwLock<HashMap<(Lang, String), String>> {
    RUNTIME_OVERRIDES.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Load runtime translation TOML files (`en.toml`, `zh.toml`, `zh-CN.toml`) from `dir`
/// matching Unla's `i18n.path` (`unla/configs/i18n/{en,zh}.toml`), overlaying the built-in catalog.
pub fn init_translations_dir(dir: &Path) -> Result<usize, String> {
    if !dir.is_dir() {
        return Err(format!("i18n path is not a directory: {}", dir.display()));
    }
    let entries = std::fs::read_dir(dir).map_err(|e| format!("read i18n dir {}: {e}", dir.display()))?;
    let mut loaded = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("toml") {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let lang = if stem.starts_with("zh") {
            Lang::Zh
        } else if stem.starts_with("en") {
            Lang::En
        } else {
            continue;
        };
        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("read i18n file {}: {e}", path.display()))?;
        for (k, v) in parse_unla_i18n_toml(&raw) {
            loaded.insert((lang, k), v);
        }
    }
    let count = loaded.len();
    if let Ok(mut guard) = overrides().write() {
        for (k, v) in loaded {
            guard.insert(k, v);
        }
    }
    Ok(count)
}

/// Parse Unla's go-i18n TOML format:
/// ```toml
/// [ErrorTenantNotFound]
/// other = "Tenant with name '{{.Name}}' not found"
/// ```
pub fn parse_unla_i18n_toml(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut current_key: Option<String> = None;

    for raw_line in raw.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let key = inner.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() {
                current_key = Some(key.to_string());
            }
            continue;
        }
        if let Some((lhs, rhs)) = line.split_once('=') {
            let field = lhs.trim();
            if field == "other" || field == "one" {
                if let Some(ref key) = current_key {
                    let val = unquote_toml_value(rhs.trim());
                    // Prefer `other` over `one` if both exist.
                    if field == "other" || !map.contains_key(key) {
                        map.insert(key.clone(), val);
                    }
                }
            }
        }
    }
    map
}

fn unquote_toml_value(s: &str) -> String {
    if let Some(rest) = s.strip_prefix('"') {
        let mut out = String::with_capacity(rest.len());
        let mut chars = rest.chars();
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => break,
                },
                '"' => break,
                other => out.push(other),
            }
        }
        out
    } else if let Some(rest) = s.strip_prefix('\'') {
        rest.split('\'').next().unwrap_or("").to_string()
    } else {
        // Strip trailing inline comment if unquoted
        s.split('#').next().unwrap_or(s).trim().to_string()
    }
}

impl Lang {
    pub fn from_headers(headers: &HeaderMap) -> Self {
        let raw = headers
            .get("x-lang")
            .or_else(|| headers.get("accept-language"))
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if raw.to_ascii_lowercase().contains("zh") {
            Lang::Zh
        } else {
            Lang::En
        }
    }

    /// Look up a localized message key aligned with `unla/configs/i18n/{en,zh}.toml`.
    /// Runtime TOML entries loaded via [`init_translations_dir`] take precedence over the built-in catalog.
    pub fn msg(&self, key: &str) -> Cow<'static, str> {
        if let Some(lock) = RUNTIME_OVERRIDES.get()
            && let Ok(guard) = lock.read()
            && let Some(val) = guard.get(&(*self, key.to_string()))
        {
            return Cow::Owned(val.clone());
        }
        Cow::Borrowed(self.builtin_msg(key))
    }

    fn builtin_msg(&self, key: &str) -> &'static str {
        match (self, key) {
            // Common & Auth
            (Lang::Zh, "ErrorUnauthorized" | "unauthorized") => "未授权访问，请先登录",
            (Lang::En, "ErrorUnauthorized" | "unauthorized") => "Unauthorized access",
            (Lang::Zh, "ErrorInvalidToken") => "无效或已过期的令牌",
            (Lang::En, "ErrorInvalidToken") => "Invalid or expired token",
            (Lang::Zh, "ErrorForbidden" | "admin_required") => "禁止访问",
            (Lang::En, "ErrorForbidden" | "admin_required") => "Access forbidden",
            (Lang::Zh, "ErrorNotFound" | "ErrorResourceNotFound" | "not_found") => "资源未找到",
            (Lang::En, "ErrorNotFound" | "ErrorResourceNotFound" | "not_found") => "Resource not found",
            (Lang::Zh, "ErrorBadRequest" | "bad_request") => "请求无效",
            (Lang::En, "ErrorBadRequest" | "bad_request") => "Bad request",
            (Lang::Zh, "ErrorConflict" | "conflict") => "资源冲突",
            (Lang::En, "ErrorConflict" | "conflict") => "Resource conflict",
            (Lang::Zh, "ErrorInternalServer") => "服务器内部错误",
            (Lang::En, "ErrorInternalServer") => "Internal server error",
            (Lang::Zh, "ErrorMethodNotAllowed") => "方法不允许",
            (Lang::En, "ErrorMethodNotAllowed") => "Method not allowed",
            (Lang::Zh, "ErrorTooManyRequests") => "请求过于频繁",
            (Lang::En, "ErrorTooManyRequests") => "Too many requests",
            (Lang::Zh, "ErrorServiceUnavailable") => "服务不可用",
            (Lang::En, "ErrorServiceUnavailable") => "Service unavailable",
            (Lang::Zh, "ErrorGatewayTimeout") => "网关超时",
            (Lang::En, "ErrorGatewayTimeout") => "Gateway timeout",
            (Lang::Zh, "ErrorUnsupportedMedia") => "不支持的媒体类型",
            (Lang::En, "ErrorUnsupportedMedia") => "Unsupported media type",

            // Tenant errors
            (Lang::Zh, "ErrorTenantRequired" | "ErrorTenantNameRequired") => "租户名称不能为空",
            (Lang::En, "ErrorTenantRequired" | "ErrorTenantNameRequired") => "Tenant name is required",
            (Lang::Zh, "ErrorTenantNotFound") => "找不到名为'{{.Name}}'的租户",
            (Lang::En, "ErrorTenantNotFound") => "Tenant with name '{{.Name}}' not found",
            (Lang::Zh, "ErrorRouterPrefixError") => "路由前缀必须以租户前缀开头，后跟路径分隔符",
            (Lang::En, "ErrorRouterPrefixError") => {
                "Router prefix must start with tenant prefix followed by a path separator"
            }
            (Lang::Zh, "ErrorTenantPermissionError") => "您没有权限访问此租户",
            (Lang::En, "ErrorTenantPermissionError") => "You do not have permission to access this tenant",
            (Lang::Zh, "ErrorTenantDisabled") => "租户已被禁用",
            (Lang::En, "ErrorTenantDisabled") => "Tenant is disabled",
            (Lang::Zh, "ErrorTenantRequiredFields") => "租户名称和前缀不能为空",
            (Lang::En, "ErrorTenantRequiredFields") => "Tenant name and prefix are required",
            (Lang::Zh, "ErrorTenantNameExists") => "租户名称已存在",
            (Lang::En, "ErrorTenantNameExists") => "Tenant name already exists",
            (Lang::Zh, "ErrorTenantPrefixExists") => "租户前缀已存在",
            (Lang::En, "ErrorTenantPrefixExists") => "Tenant prefix already exists",

            // User errors
            (Lang::Zh, "ErrorUserNotFound") => "用户不存在",
            (Lang::En, "ErrorUserNotFound") => "User not found",
            (Lang::Zh, "ErrorInvalidCredentials" | "invalid_credentials") => "用户名或密码错误",
            (Lang::En, "ErrorInvalidCredentials" | "invalid_credentials") => "Invalid username or password",
            (Lang::Zh, "ErrorUserDisabled") => "用户账号已禁用",
            (Lang::En, "ErrorUserDisabled") => "User account is disabled",
            (Lang::Zh, "ErrorUserNamePasswordRequired") => "用户名和密码不能为空",
            (Lang::En, "ErrorUserNamePasswordRequired") => "Username and password are required",
            (Lang::Zh, "ErrorInvalidOldPassword") => "旧密码不正确",
            (Lang::En, "ErrorInvalidOldPassword") => "Old password is incorrect",
            (Lang::Zh, "ErrorUsernameExists") => "用户名已存在",
            (Lang::En, "ErrorUsernameExists") => "Username already exists",
            (Lang::Zh, "ErrorInvalidUsername") => "用户名格式无效",
            (Lang::En, "ErrorInvalidUsername") => "Invalid username format",
            (Lang::Zh, "ErrorEmailExists") => "邮箱已存在",
            (Lang::En, "ErrorEmailExists") => "Email already exists",
            (Lang::Zh, "ErrorInvalidEmail") => "邮箱格式无效",
            (Lang::En, "ErrorInvalidEmail") => "Invalid email format",

            // MCP & Validation errors
            (Lang::Zh, "ErrorMCPServerNotFound") => "MCP服务不存在",
            (Lang::En, "ErrorMCPServerNotFound") => "MCP server not found",
            (Lang::Zh, "ErrorMCPServerExists") => "MCP服务已存在",
            (Lang::En, "ErrorMCPServerExists") => "MCP server already exists",
            (Lang::Zh, "ErrorMCPServerValidation") => "MCP服务验证失败: {{.Reason}}",
            (Lang::En, "ErrorMCPServerValidation") => "MCP server validation failed: {{.Reason}}",
            (Lang::Zh, "ErrorMCPServerNameRequired") => "MCP服务名称不能为空",
            (Lang::En, "ErrorMCPServerNameRequired") => "MCP server name is required",
            (Lang::Zh, "ErrorVersionRequired") => "版本不能为空",
            (Lang::En, "ErrorVersionRequired") => "Version is required",
            (Lang::Zh, "ErrorMCPConfigInvalid") => "MCP配置无效",
            (Lang::En, "ErrorMCPConfigInvalid") => "MCP configuration is invalid",
            (Lang::Zh, "ErrorMCPRequestFailed") => "MCP请求失败",
            (Lang::En, "ErrorMCPRequestFailed") => "MCP request failed",
            (Lang::Zh, "ErrorPrefixConflict") => "前缀与已存在的前缀冲突",
            (Lang::En, "ErrorPrefixConflict") => "Prefix conflicts with existing prefix",
            (Lang::Zh, "ErrorValidationFailed") => "验证失败：{{.Reason}}",
            (Lang::En, "ErrorValidationFailed") => "Validation failed: {{.Reason}}",
            (Lang::Zh, "ErrorInvalidYaml") => "无效的YAML格式",
            (Lang::En, "ErrorInvalidYaml") => "Invalid YAML format",
            (Lang::Zh, "ErrorInvalidJson") => "无效的JSON格式",
            (Lang::En, "ErrorInvalidJson") => "Invalid JSON format",
            (Lang::Zh, "ErrorRequiredField") => "必填字段缺失",
            (Lang::En, "ErrorRequiredField") => "Required field is missing",

            // Success messages
            (Lang::Zh, "SuccessLogin") => "登录成功",
            (Lang::En, "SuccessLogin") => "Login successful",
            (Lang::Zh, "SuccessPasswordChanged") => "密码修改成功",
            (Lang::En, "SuccessPasswordChanged") => "Password changed successfully",
            (Lang::Zh, "SuccessUserCreated") => "用户创建成功",
            (Lang::En, "SuccessUserCreated") => "User created successfully",
            (Lang::Zh, "SuccessUserUpdated") => "用户更新成功",
            (Lang::En, "SuccessUserUpdated") => "User updated successfully",
            (Lang::Zh, "SuccessUserDeleted") => "用户删除成功",
            (Lang::En, "SuccessUserDeleted") => "User deleted successfully",
            (Lang::Zh, "SuccessUserInfo") => "获取用户信息成功",
            (Lang::En, "SuccessUserInfo") => "User information retrieved successfully",
            (Lang::Zh, "SuccessUserWithTenants") => "获取用户及租户信息成功",
            (Lang::En, "SuccessUserWithTenants") => "User with tenants retrieved successfully",
            (Lang::Zh, "SuccessUserTenantsUpdated") => "用户租户更新成功",
            (Lang::En, "SuccessUserTenantsUpdated") => "User tenants updated successfully",
            (Lang::Zh, "SuccessTenantInfo") => "获取租户信息成功",
            (Lang::En, "SuccessTenantInfo") => "Tenant information retrieved successfully",
            (Lang::Zh, "SuccessTenantCreated") => "租户创建成功",
            (Lang::En, "SuccessTenantCreated") => "Tenant created successfully",
            (Lang::Zh, "SuccessTenantUpdated") => "租户更新成功",
            (Lang::En, "SuccessTenantUpdated") => "Tenant updated successfully",
            (Lang::Zh, "SuccessTenantDeleted") => "租户删除成功",
            (Lang::En, "SuccessTenantDeleted") => "Tenant deleted successfully",
            (Lang::Zh, "SuccessMCPServerList") => "获取MCP服务列表成功",
            (Lang::En, "SuccessMCPServerList") => "MCP server list retrieved successfully",
            (Lang::Zh, "SuccessMCPServerCreated") => "MCP服务创建成功",
            (Lang::En, "SuccessMCPServerCreated") => "MCP server created successfully",
            (Lang::Zh, "SuccessMCPServerUpdated") => "MCP服务更新成功",
            (Lang::En, "SuccessMCPServerUpdated") => "MCP server updated successfully",
            (Lang::Zh, "SuccessMCPServerDeleted") => "MCP服务删除成功",
            (Lang::En, "SuccessMCPServerDeleted") => "MCP server deleted successfully",
            (Lang::Zh, "SuccessMCPServerSynced") => "MCP服务同步成功",
            (Lang::En, "SuccessMCPServerSynced") => "MCP server synced successfully",
            (Lang::Zh, "SuccessMCPConfigVersions") => "获取配置版本列表成功",
            (Lang::En, "SuccessMCPConfigVersions") => "Configuration versions retrieved successfully",
            (Lang::Zh, "SuccessMCPCapabilities") => "获取MCP能力信息成功",
            (Lang::En, "SuccessMCPCapabilities") => "MCP capabilities retrieved successfully",
            (Lang::Zh, "SuccessOpenAPIImported") => "OpenAPI规范导入成功",
            (Lang::En, "SuccessOpenAPIImported") => "OpenAPI specification imported successfully",

            (Lang::Zh, _) => "服务器内部错误",
            (Lang::En, _) => "Internal server error",
        }
    }

    pub fn msg_with(&self, key: &str, params: &[(&str, &str)]) -> String {
        let mut out = self.msg(key).into_owned();
        for (k, v) in params {
            out = out.replace(&format!("{{{{.{k}}}}}"), v);
        }
        out
    }
}

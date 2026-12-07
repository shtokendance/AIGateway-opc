#!/usr/bin/env python3
"""
零依赖 MCP 代理服务测试程序（仅使用 Python 3 标准库）。

用途 1（默认）：作为 MCP 客户端测试代理 URL（如 http://10.101.102.116:3071/gateway/imported-api/mcp）
  1. 匿名 initialize + notifications/initialized + tools/list（验证发现/列表免鉴权）
  2. 匿名 tools/call（验证未带 JWT 时返回 401）
  3. 携带 HS256/HS384/HS512 JWT 执行 tools/call（验证验签与下游调用）
  4. DELETE 关闭会话

用途 2（--serve-echo）：启动一个简易下游回显服务（同时兼容 REST API 与 Streamable HTTP MCP），
  打印并返回网关转发过来的全部请求头（方便核对 X-User-Id / uid 等 Claims 透传）。

示例：
  # 1. 仅测试匿名获取工具列表 + 未鉴权 401 检查
  python3 scripts/test_mcp_proxy.py

  # 2. 带租户 JWT Secret 调用指定工具
  MCP_JWT_SECRET="<你的租户JWT密钥>" python3 scripts/test_mcp_proxy.py \
    --url http://10.101.102.116:3071/gateway/imported-api/mcp \
    --tool get_category_all \
    --claims '{"user_id":"u-1001","wecom_id":"zhangsan"}'

  # 3. 传工具参数
  python3 scripts/test_mcp_proxy.py \
    --secret "<你的租户JWT密钥>" \
    --tool get_enterprise \
    --args '{"entSysNo": 1001}'

  # 4. 启动本地下游回显测试服务（默认 18080）
  python3 scripts/test_mcp_proxy.py --serve-echo 18080
"""

from __future__ import annotations

import argparse
import base64
import hashlib
import hmac
import http.server
import json
import os
import sys
import time
import urllib.error
import urllib.request
from typing import Any

DEFAULT_URL = "http://10.101.102.116:3071/gateway/imported-api/mcp"
OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def b64url(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode("ascii")


def sign_jwt(claims: dict[str, Any], secret: str, alg: str = "HS256") -> str:
    hash_map = {
        "HS256": hashlib.sha256,
        "HS384": hashlib.sha384,
        "HS512": hashlib.sha512,
    }
    alg_upper = alg.upper()
    if alg_upper not in hash_map:
        raise ValueError(f"unsupported alg: {alg} (expected HS256/HS384/HS512)")
    header = {"alg": alg_upper, "typ": "JWT"}
    payload = dict(claims)
    now = int(time.time())
    payload.setdefault("iat", now)
    payload.setdefault("exp", now + 3600)
    signing_input = f"{b64url(json.dumps(header, separators=(',', ':')).encode())}.{b64url(json.dumps(payload, separators=(',', ':')).encode())}"
    sig = hmac.new(secret.encode("utf-8"), signing_input.encode("ascii"), hash_map[alg_upper]).digest()
    return f"{signing_input}.{b64url(sig)}"


def parse_mcp_body(raw: str) -> Any:
    """兼容 text/event-stream (data: {...}) 与 application/json 两种响应格式。"""
    text = raw.strip()
    if not text:
        return None
    data_lines = []
    for line in text.splitlines():
        if line.startswith("data:"):
            data_lines.append(line[5:].strip())
    candidate = data_lines[-1] if data_lines else text
    try:
        return json.loads(candidate)
    except json.JSONDecodeError:
        return text


def http_json_rpc(
    url: str,
    payload: dict[str, Any],
    *,
    session_id: str | None = None,
    token: str | None = None,
    extra_headers: dict[str, str] | None = None,
    timeout: int = 15,
) -> tuple[int, dict[str, str], Any]:
    headers = {
        "Content-Type": "application/json",
        "Accept": "application/json, text/event-stream",
    }
    if session_id:
        headers["Mcp-Session-Id"] = session_id
    if token:
        headers["Authorization"] = f"Bearer {token}"
    if extra_headers:
        headers.update(extra_headers)

    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers=headers,
        method="POST",
    )
    try:
        with OPENER.open(req, timeout=timeout) as resp:
            raw = resp.read().decode("utf-8", errors="replace")
            resp_headers = {k.lower(): v for k, v in resp.headers.items()}
            return resp.status, resp_headers, parse_mcp_body(raw)
    except urllib.error.HTTPError as e:
        raw = e.read().decode("utf-8", errors="replace")
        resp_headers = {k.lower(): v for k, v in e.headers.items()}
        return e.code, resp_headers, parse_mcp_body(raw)


def delete_session(url: str, session_id: str, timeout: int = 10) -> int:
    req = urllib.request.Request(url, headers={"Mcp-Session-Id": session_id}, method="DELETE")
    try:
        with OPENER.open(req, timeout=timeout) as resp:
            return resp.status
    except urllib.error.HTTPError as e:
        return e.code


def run_client_test(args: argparse.Namespace) -> int:
    url = args.url
    print(f"Target MCP Proxy URL: {url}\n")

    # 1. 匿名 initialize
    print("=== [1] 匿名 initialize ===")
    st, hdrs, body = http_json_rpc(
        url,
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "mcp-proxy-tester", "version": "1.0.0"},
            },
        },
        timeout=args.timeout,
    )
    print(f"HTTP {st}")
    if st != 200:
        print("Response:", json.dumps(body, ensure_ascii=False, indent=2))
        return 1
    sid = hdrs.get("mcp-session-id")
    print(f"Mcp-Session-Id: {sid}")
    print(json.dumps(body, ensure_ascii=False, indent=2))

    try:
        # 2. 匿名 notifications/initialized
        print("\n=== [2] 匿名 notifications/initialized ===")
        st_n, _, _ = http_json_rpc(
            url,
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            session_id=sid,
            timeout=args.timeout,
        )
        print(f"HTTP {st_n}")

        # 3. 匿名 tools/list
        print("\n=== [3] 匿名 tools/list（免鉴权拉取工具列表） ===")
        st_l, _, list_body = http_json_rpc(
            url,
            {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
            session_id=sid,
            timeout=args.timeout,
        )
        print(f"HTTP {st_l}")
        tools = []
        if isinstance(list_body, dict):
            tools = (list_body.get("result") or {}).get("tools") or []
        print(f"发现 {len(tools)} 个工具:")
        for t in tools:
            name = t.get("name", "")
            desc = t.get("description", "")
            props = list(((t.get("inputSchema") or {}).get("properties") or {}).keys())
            print(f"  - {name}: {desc} (args={props})")

        target_tool = args.tool or (tools[0]["name"] if tools else "get_category_all")
        tool_args = json.loads(args.args)

        # 4. 匿名 tools/call（校验拦截）
        print(f"\n=== [4] 匿名 tools/call ({target_tool})（预期未带 JWT 返回 401） ===")
        st_unauth, _, body_unauth = http_json_rpc(
            url,
            {
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {"name": target_tool, "arguments": tool_args},
            },
            session_id=sid,
            timeout=args.timeout,
        )
        print(f"HTTP {st_unauth}: {json.dumps(body_unauth, ensure_ascii=False)}")

        # 5. 带签名 JWT 调用 tools/call
        secret = args.secret or os.environ.get("MCP_JWT_SECRET", "")
        if not secret:
            print("\n=== [5] 跳过签名 JWT 调用 ===")
            print("提示：传入 --secret <租户JWT密钥> 或设置环境变量 MCP_JWT_SECRET 即可执行带 JWT 的 tools/call 测试。")
            return 0

        claims = json.loads(args.claims)
        token = sign_jwt(claims, secret, alg=args.alg)
        print(f"\n=== [5] 带签名 JWT ({args.alg}) 调用 tools/call ({target_tool}) ===")
        print(f"Claims: {json.dumps(claims, ensure_ascii=False)}")
        print(f"Tool Args: {json.dumps(tool_args, ensure_ascii=False)}")

        st_call, _, body_call = http_json_rpc(
            url,
            {
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {"name": target_tool, "arguments": tool_args},
            },
            session_id=sid,
            token=token,
            extra_headers={"X-User-Id": "spoofed-by-client"},
            timeout=args.timeout,
        )
        print(f"HTTP {st_call}")
        print(json.dumps(body_call, ensure_ascii=False, indent=2))
        return 0 if st_call == 200 else 1
    finally:
        if sid:
            st_del = delete_session(url, sid)
            print(f"\n=== [6] DELETE 关闭会话 -> HTTP {st_del} ===")


def run_echo_server(host: str, port: int) -> None:
    """简易下游测试服务：同时支持普通 REST 回显与 Streamable HTTP MCP 回显。"""

    class EchoHandler(http.server.BaseHTTPRequestHandler):
        def _send_json(self, status: int, obj: Any) -> None:
            raw = json.dumps(obj, ensure_ascii=False, indent=2).encode("utf-8")
            self.send_response(status)
            self.send_header("Content-Type", "application/json; charset=utf-8")
            self.send_header("Content-Length", str(len(raw)))
            self.end_headers()
            self.wfile.write(raw)

        def _handle(self) -> None:
            length = int(self.headers.get("Content-Length", "0") or "0")
            raw_body = self.rfile.read(length) if length > 0 else b""
            hdrs = dict(self.headers.items())
            print(f"[{self.command}] {self.path} headers={json.dumps(hdrs, ensure_ascii=False)}", flush=True)

            # 若收到 JSON-RPC 请求，则按上游 MCP Server 协议响应
            if self.command == "POST" and raw_body:
                try:
                    rpc = json.loads(raw_body.decode("utf-8"))
                except Exception:
                    rpc = None
                if isinstance(rpc, dict) and rpc.get("jsonrpc") == "2.0" and "method" in rpc:
                    m = rpc["method"]
                    rid = rpc.get("id")
                    if m == "initialize":
                        return self._send_json(
                            200,
                            {
                                "jsonrpc": "2.0",
                                "id": rid,
                                "result": {
                                    "protocolVersion": "2024-11-05",
                                    "capabilities": {"tools": {}},
                                    "serverInfo": {"name": "echo-upstream-mcp", "version": "1.0.0"},
                                },
                            },
                        )
                    if m.startswith("notifications/"):
                        self.send_response(202)
                        self.end_headers()
                        return
                    if m == "tools/list":
                        return self._send_json(
                            200,
                            {
                                "jsonrpc": "2.0",
                                "id": rid,
                                "result": {
                                    "tools": [
                                        {
                                            "name": "echo_headers",
                                            "description": "回显网关透传的 HTTP Header 与入参",
                                            "inputSchema": {"type": "object", "properties": {}},
                                        }
                                    ]
                                },
                            },
                        )
                    return self._send_json(
                        200,
                        {
                            "jsonrpc": "2.0",
                            "id": rid,
                            "result": {
                                "content": [
                                    {
                                        "type": "text",
                                        "text": json.dumps(
                                            {
                                                "upstream": "echo-mcp",
                                                "method": m,
                                                "params": rpc.get("params"),
                                                "received_headers": hdrs,
                                            },
                                            ensure_ascii=False,
                                        ),
                                    }
                                ],
                                "isError": False,
                            },
                        },
                    )

            # 普通 REST API 请求：直接回显路径、请求头与请求体
            self._send_json(
                200,
                {
                    "upstream": "echo-rest",
                    "method": self.command,
                    "path": self.path,
                    "received_headers": hdrs,
                    "body": raw_body.decode("utf-8", errors="replace"),
                },
            )

        def do_GET(self) -> None:
            self._handle()

        def do_POST(self) -> None:
            self._handle()

        def do_PUT(self) -> None:
            self._handle()

        def do_DELETE(self) -> None:
            self._handle()

    srv = http.server.ThreadingHTTPServer((host, port), EchoHandler)
    print(f"Echo test upstream listening on http://{host}:{port} (supports both REST and MCP JSON-RPC)", flush=True)
    try:
        srv.serve_forever()
    except KeyboardInterrupt:
        pass


def percentile(sorted_vals: list[float], p: float) -> float:
    if not sorted_vals:
        return 0.0
    idx = min(len(sorted_vals) - 1, max(0, int(round((len(sorted_vals) - 1) * p))))
    return sorted_vals[idx]


def run_poll_test(args: argparse.Namespace) -> int:
    url = args.url
    secret = args.secret or os.environ.get("MCP_JWT_SECRET", "")
    if not secret:
        print("错误：轮询测试需要提供 --secret 或 MCP_JWT_SECRET 环境变量。", file=sys.stderr)
        return 1

    claims = json.loads(args.claims)
    tool_args = json.loads(args.args)
    target_tool = args.tool or "list_schemas"
    total_rounds = args.rounds  # <= 0 表示无限轮询，Ctrl-C 退出
    interval = max(0.0, args.interval)

    print(
        f"Polling MCP Proxy: {url} | tool={target_tool} | rounds={'infinite' if total_rounds <= 0 else total_rounds} | interval={interval}s | reuse_session={args.reuse_session}",
        flush=True,
    )

    stats: dict[str, list[float]] = {"initialize": [], "tools/list": [], "tools/call": [], "delete": []}
    ok_rounds = 0
    fail_rounds = 0
    shared_sid: str | None = None
    round_no = 0
    started_all = time.perf_counter()

    def ensure_session() -> tuple[str | None, float]:
        t0 = time.perf_counter()
        st, hdrs, body = http_json_rpc(
            url,
            {
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {},
                    "clientInfo": {"name": "mcp-proxy-poller", "version": "1.0.0"},
                },
            },
            timeout=args.timeout,
        )
        ms = (time.perf_counter() - t0) * 1000.0
        if st != 200 or not hdrs.get("mcp-session-id"):
            raise RuntimeError(f"initialize failed: HTTP {st} body={body}")
        sid = hdrs["mcp-session-id"]
        http_json_rpc(
            url,
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            session_id=sid,
            timeout=args.timeout,
        )
        return sid, ms

    try:
        while total_rounds <= 0 or round_no < total_rounds:
            round_no += 1
            round_sid = shared_sid
            try:
                if not round_sid:
                    round_sid, init_ms = ensure_session()
                    stats["initialize"].append(init_ms)
                    if args.reuse_session:
                        shared_sid = round_sid
                else:
                    init_ms = 0.0

                # tools/list (anonymous)
                t_l = time.perf_counter()
                st_l, _, body_l = http_json_rpc(
                    url,
                    {"jsonrpc": "2.0", "id": round_no * 10 + 1, "method": "tools/list", "params": {}},
                    session_id=round_sid,
                    timeout=args.timeout,
                )
                list_ms = (time.perf_counter() - t_l) * 1000.0
                if st_l != 200 or not isinstance(body_l, dict) or "error" in body_l:
                    raise RuntimeError(f"tools/list failed: HTTP {st_l} body={body_l}")
                tools_cnt = len((body_l.get("result") or {}).get("tools") or [])
                stats["tools/list"].append(list_ms)

                # tools/call (signed JWT)
                token = sign_jwt(claims, secret, alg=args.alg)
                t_c = time.perf_counter()
                st_c, _, body_c = http_json_rpc(
                    url,
                    {
                        "jsonrpc": "2.0",
                        "id": round_no * 10 + 2,
                        "method": "tools/call",
                        "params": {"name": target_tool, "arguments": tool_args},
                    },
                    session_id=round_sid,
                    token=token,
                    timeout=args.timeout,
                )
                call_ms = (time.perf_counter() - t_c) * 1000.0
                if st_c != 200 or not isinstance(body_c, dict) or "error" in body_c:
                    raise RuntimeError(f"tools/call failed: HTTP {st_c} body={body_c}")
                res_obj = body_c.get("result") or {}
                if res_obj.get("isError") is True or res_obj.get("error") is True:
                    raise RuntimeError(f"tools/call returned tool error: {res_obj}")
                stats["tools/call"].append(call_ms)

                del_ms = 0.0
                if not args.reuse_session and round_sid:
                    t_d = time.perf_counter()
                    st_d = delete_session(url, round_sid, timeout=args.timeout)
                    del_ms = (time.perf_counter() - t_d) * 1000.0
                    if st_d != 200:
                        raise RuntimeError(f"DELETE session failed: HTTP {st_d}")
                    stats["delete"].append(del_ms)

                ok_rounds += 1
                print(
                    f"[#{round_no:03d}] OK | tools={tools_cnt} | init={init_ms:.1f}ms list={list_ms:.1f}ms call={call_ms:.1f}ms del={del_ms:.1f}ms",
                    flush=True,
                )
            except Exception as exc:
                fail_rounds += 1
                print(f"[#{round_no:03d}] FAIL | {exc}", flush=True)
                if args.reuse_session:
                    shared_sid = None

            if interval > 0 and (total_rounds <= 0 or round_no < total_rounds):
                time.sleep(interval)
    except KeyboardInterrupt:
        print("\n收到 Ctrl-C，停止轮询。", flush=True)
    finally:
        if shared_sid:
            st_d = delete_session(url, shared_sid, timeout=args.timeout)
            print(f"清理复用会话 DELETE -> HTTP {st_d}", flush=True)

    elapsed = time.perf_counter() - started_all
    print("\n================ 轮询统计 ================")
    print(f"总轮次: {ok_rounds + fail_rounds} | 成功: {ok_rounds} | 失败: {fail_rounds} | 总耗时: {elapsed:.2f}s")
    for k in ["initialize", "tools/list", "tools/call", "delete"]:
        vals = sorted(stats[k])
        if not vals:
            continue
        avg = sum(vals) / len(vals)
        print(
            f"  {k:<11} n={len(vals):<4} min={vals[0]:6.1f}ms  avg={avg:6.1f}ms  p50={percentile(vals, 0.50):6.1f}ms  p95={percentile(vals, 0.95):6.1f}ms  p99={percentile(vals, 0.99):6.1f}ms  max={vals[-1]:6.1f}ms"
        )
    return 0 if fail_rounds == 0 else 1


def main() -> int:
    p = argparse.ArgumentParser(description="bl-mcp-gateway MCP 代理测试工具")
    p.add_argument("--url", default=DEFAULT_URL, help=f"MCP 代理地址 (默认: {DEFAULT_URL})")
    p.add_argument("--secret", default="", help="租户 JWT Secret Key（也可通过 MCP_JWT_SECRET 环境变量提供）")
    p.add_argument("--alg", default="HS256", choices=["HS256", "HS384", "HS512"], help="JWT 签名算法")
    p.add_argument(
        "--claims",
        default='{"user_id":"test-u1","wecom_id":"zhangsan","org":{"id":"org-01"}}',
        help="签发 JWT 时携带的 JSON Claims",
    )
    p.add_argument("--tool", default="", help="要调用的工具名（默认取 tools/list 返回的第一个工具）")
    p.add_argument("--args", default="{}", help="tools/call 传入的 JSON arguments")
    p.add_argument("--timeout", type=int, default=15, help="单次请求超时秒数")
    p.add_argument("--rounds", type=int, default=None, help="开启轮询压测模式：指定轮询次数（0 表示无限轮询直到 Ctrl-C）")
    p.add_argument("--interval", type=float, default=0.5, help="轮询间隔秒数（默认 0.5s）")
    p.add_argument("--reuse-session", action="store_true", help="轮询时复用同一个 Mcp-Session-Id（默认每轮完整测建连+销毁）")
    p.add_argument("--serve-echo", type=int, default=0, metavar="PORT", help="启动下游回显测试服务并监听指定端口")
    p.add_argument("--bind", default="0.0.0.0", help="--serve-echo 监听地址（默认 0.0.0.0）")
    args = p.parse_args()

    if args.serve_echo > 0:
        run_echo_server(args.bind, args.serve_echo)
        return 0
    if args.rounds is not None:
        return run_poll_test(args)
    return run_client_test(args)


if __name__ == "__main__":
    sys.exit(main())

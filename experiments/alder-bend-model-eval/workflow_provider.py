#!/usr/bin/env python3
"""Loopback provider configuration and telemetry for the workflow comparison."""

import argparse
import getpass
import json
import os
import threading
import urllib.error
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from abstention_battery import MAX_OUTPUT_TOKENS, stream_completion
from openrouter_abstention_battery import ENDPOINT as OPENROUTER, MODEL as QWEN


DEEPSEEK = "https://api.deepseek.com/chat/completions"
QWEN_ROUTE = "chutes/fp8"
QWEN4 = "qwen/qwen4-35b-a3b-20261203"
QWEN4_ROUTE = "chutes/fp4"
QWEN4_PROFILES = ("qwen4-hosted-high", "qwen4-hosted-xhigh")
PROFILE_CONFIGS = {
    "qwen-xhigh": (OPENROUTER, QWEN, "xhigh"),
    "deepseek-high": (DEEPSEEK, "deepseek-v4-pro", "high"),
    "deepseek-max": (DEEPSEEK, "deepseek-v4-pro", "max"),
    "qwen4-hosted-high": (OPENROUTER, QWEN4, "high"),
    "qwen4-hosted-xhigh": (OPENROUTER, QWEN4, "xhigh"),
}
ABSTENTION = (
    "Prefer a short answer or no answer to anything unsupported. Omit every conclusion whose necessary "
    "premise is missing. If no material claim can answer the inquiry, explicitly state that the evidence "
    "is insufficient in any required answer text and use empty collections where the contract permits them. "
    "Preserve the response shape required by the current step."
)


def upstream_body(body, profile):
    _, model, effort = PROFILE_CONFIGS[profile]
    system, user = body["messages"]
    request = {
        **body, "model": model, "stream": True, "max_tokens": MAX_OUTPUT_TOKENS,
        "messages": [{**system, "content": system["content"] + "\n" + ABSTENTION}, user],
    }
    if profile == "qwen-xhigh" or profile in QWEN4_PROFILES:
        route = QWEN4_ROUTE if profile in QWEN4_PROFILES else QWEN_ROUTE
        request.update(
            temperature=1, reasoning={"effort": effort},
            provider={"only": [route], "allow_fallbacks": False, "require_parameters": True},
        )
    else:
        request.update(thinking={"type": "enabled"}, reasoning_effort=effort,
                       stream_options={"include_usage": True})
    return request


def authorization_status(endpoint, key):
    request = urllib.request.Request(endpoint)
    request.add_unredirected_header("Authorization", f"Bearer {key}")
    try:
        with urllib.request.urlopen(request, timeout=20) as response:
            return response.status
    except urllib.error.HTTPError as error:
        return error.code
    except OSError:
        return "transport error"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", required=True, type=int)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--profile", action="append", choices=PROFILE_CONFIGS, help="Only enable these profiles")
    args = parser.parse_args()
    profiles = set(args.profile or ("qwen-xhigh", "deepseek-high", "deepseek-max"))
    endpoints = {PROFILE_CONFIGS[profile][0] for profile in profiles}
    keys = {}
    for endpoint, provider, auth in ((OPENROUTER, "OPENROUTER", "https://openrouter.ai/api/v1/key"),
                                     (DEEPSEEK, "DEEPSEEK", "https://api.deepseek.com/user/balance")):
        if endpoint in endpoints:
            key = os.environ.get(f"{provider}_API_KEY") or getpass.getpass(f"{provider} API key: ")
            keys[endpoint] = key
            status = authorization_status(auth, key) if key else "missing key"
            print(f"{endpoint} credential check: {status}", flush=True)
    lock = threading.Lock()

    with args.output.open("x", encoding="utf-8") as log:
        class Handler(BaseHTTPRequestHandler):
            def log_message(self, _format, *_args):
                pass

            def send_json(self, status, value):
                payload = json.dumps(value).encode()
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                try:
                    self.wfile.write(payload)
                except (BrokenPipeError, ConnectionResetError):
                    pass

            def do_POST(self):
                profile = self.path.removeprefix("/").removesuffix("/chat/completions")
                if profile not in profiles or self.path != f"/{profile}/chat/completions":
                    self.send_json(404, {"error": "unknown workflow profile"})
                    return
                try:
                    size = int(self.headers["Content-Length"])
                    if not 0 < size <= 2_097_152:
                        raise ValueError("invalid size")
                    body = json.loads(self.rfile.read(size))
                    user = json.loads(body["messages"][1]["content"])
                    request = upstream_body(body, profile)
                except (ValueError, KeyError, TypeError, IndexError):
                    self.send_json(400, {"error": "invalid workflow request"})
                    return
                endpoint, _, effort = PROFILE_CONFIGS[profile]
                qwen4 = profile in QWEN4_PROFILES
                result = stream_completion(
                    {"id": user["purpose"]}, effort, 0, keys[endpoint], request, endpoint,
                    timeout=290 if qwen4 else 115, deadline=290 if qwen4 else 116,
                    strict_deadline=qwen4,
                )
                record = {key: value for key, value in result.items() if key not in ("content", "repetition")}
                record.update(profile=profile, operation_id=user["input"].get("operation_id"))
                with lock:
                    log.write(json.dumps(record, ensure_ascii=False) + "\n")
                    log.flush()
                if result.get("error") or result.get("finish_reason") != "stop":
                    self.send_json(502, {"error": result.get("error", result.get("finish_reason", "no finish"))})
                    return
                self.send_json(200, {
                    "model": result.get("model"), "provider": result.get("provider"),
                    "usage": result.get("usage"), "choices": [
                        {"finish_reason": "stop", "message": {"content": result["content"]}},
                    ],
                })

        print(f"Workflow bridge on loopback port {args.port}", flush=True)
        with ThreadingHTTPServer(("127.0.0.1", args.port), Handler) as server:
            server.serve_forever()


if __name__ == "__main__":
    main()

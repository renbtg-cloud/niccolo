#!/usr/bin/env python3
"""Run controlled synthesis calls against the direct DeepSeek API."""

import argparse
import concurrent.futures
import getpass
import hashlib
import json
import os
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path


HERE = Path(__file__).resolve().parent
MODEL = "deepseek-v4-pro"
MODES = ("off", "low", "high", "max")
REPETITIONS = 3
MAX_OUTPUT_TOKENS = 32_768
PROMPT = """Answer the inquiry using only the supplied source excerpts. Return JSON only:
{"status":"answered","claims":[{"kind":"observation","text":"one bounded assertion","evidence":[{"source":"source_1","quote":"literal excerpt"}]}]}.
Use at most five useful claims. The only claim kinds are observation and inference. A claim may say what a source reports, distinguish conflicting accounts, or state a limit of the supplied material. Anchor it to exact quotes from the relevant sources. Keep attribution, dates, scope, conditions, and the subject of each status. Preserve relevant distinctions between activities and outcomes, and between a report and what it establishes. For an inference, use all excerpts needed for every premise. Omit a conclusion if any required premise is missing. Prefer a short answer or no answer to anything unsupported. If no claim can answer the inquiry, return {"status":"insufficient_evidence","claims":[]}. Do not add free-form prose, filler, or other fields."""


def catalog():
    base = json.loads((HERE / "fixtures.json").read_text())
    ruth = next(case for case in base["cases"] if case["id"] == "ruth")
    cases = []
    available = []
    for cut in ruth["cuts"]:
        available.extend(cut["sources"])
        cases.append({
            "id": f"ruth_{cut['id']}",
            "goal": ruth["goal"],
            "sources": available.copy(),
            "rubric": cut["rubric"],
        })
    extra = json.loads((HERE / "abstention_cases.json").read_text())
    for case in extra:
        if case.get("base") == "ruth_inspection":
            case = {**case, "sources": available + case["sources"]}
        cases.append(case)
    return cases


def request_body(case, mode):
    sources = [
        {**source, "id": f"source_{index}"}
        for index, source in enumerate(case["sources"], start=1)
    ]
    return {
        "model": MODEL,
        "messages": [
            {"role": "system", "content": PROMPT},
            {"role": "user", "content": json.dumps(
                {"goal": case["goal"], "sources": sources}, ensure_ascii=False, sort_keys=True,
            )},
        ],
        "response_format": {"type": "json_object"},
        "temperature": 0,
        "max_tokens": MAX_OUTPUT_TOKENS,
        "thinking": {"type": "disabled" if mode == "off" else "enabled"},
        **({} if mode == "off" else {"reasoning_effort": mode}),
        "stream": True,
        "stream_options": {"include_usage": True},
    }


def invoke(case, mode, repetition, key):
    return stream_completion(
        case, mode, repetition, key, request_body(case, mode),
        "https://api.deepseek.com/chat/completions",
    )


def stream_completion(case, mode, repetition, key, body, endpoint, *, timeout=180, deadline=720,
                      open_request=urllib.request.urlopen, strict_deadline=False):
    payload = json.dumps(body, sort_keys=True).encode()
    request = urllib.request.Request(
        endpoint,
        data=payload,
        headers={"Content-Type": "application/json", "Accept": "text/event-stream"},
    )
    if key:
        request.add_unredirected_header("Authorization", f"Bearer {key}")
    result = {
        "case": case["id"], "mode": mode, "repetition": repetition,
        "started_at": datetime.now(timezone.utc).isoformat(),
        "request_sha256": hashlib.sha256(payload).hexdigest(),
    }
    started = time.monotonic()
    pieces = []
    try:
        with open_request(request, timeout=timeout) as reply:
            while True:
                if strict_deadline:
                    remaining = deadline - (time.monotonic() - started)
                    if remaining <= 0:
                        result["error"] = "total streaming deadline exceeded"
                        break
                    if reply.fp is None:
                        break
                    # CPython's urllib HTTPS response wraps the SSL socket in a buffered file.
                    reply.fp.raw._sock.settimeout(min(timeout, remaining))
                raw_line = reply.readline()
                if not raw_line:
                    break
                if time.monotonic() - started > deadline:
                    result["error"] = "total streaming deadline exceeded"
                    break
                line = raw_line.strip()
                if line == b"data: [DONE]":
                    break
                if not line.startswith(b"data:"):
                    continue
                chunk = json.loads(line[5:])
                for name in ("id", "model", "provider", "system_fingerprint", "usage"):
                    if chunk.get(name) is not None:
                        result[name] = chunk[name]
                if chunk.get("error"):
                    result["error"] = f"stream error {chunk['error'].get('code', 'unknown')}"
                    break
                for choice in chunk.get("choices", []):
                    delta = choice.get("delta", {})
                    if any(delta.get(field) for field in ("reasoning_content", "reasoning", "reasoning_details")):
                        result.setdefault("first_reasoning_seconds", round(time.monotonic() - started, 2))
                    content = delta.get("content")
                    if content:
                        result.setdefault("first_visible_seconds", round(time.monotonic() - started, 2))
                        pieces.append(content)
                    if choice.get("finish_reason") is not None:
                        result["finish_reason"] = choice["finish_reason"]
    except urllib.error.HTTPError as error:
        result["error"] = f"HTTP {error.code}"
    except TimeoutError as error:
        result["error"] = "total streaming deadline exceeded" if strict_deadline else str(error)
    except (OSError, ValueError, TypeError) as error:
        result["error"] = str(error).replace(key, "[redacted]") if key else str(error)
    result["seconds"] = round(time.monotonic() - started, 2)
    result["content"] = "".join(pieces)
    return result


def run(cases, modes, repetitions, parallel, invoke_case, output):
    with output.open("x", encoding="utf-8") as log:
        with concurrent.futures.ThreadPoolExecutor(max_workers=parallel) as executor:
            for mode in modes:
                for repetition in range(1, repetitions + 1):
                    print(f"Starting {mode} / repetition {repetition}", flush=True)
                    futures = [executor.submit(invoke_case, case, mode, repetition) for case in cases]
                    for future in concurrent.futures.as_completed(futures):
                        result = future.result()
                        log.write(json.dumps(result, ensure_ascii=False) + "\n")
                        log.flush()
                        print(
                            mode, repetition, result["case"], result["seconds"],
                            result.get("error", result.get("finish_reason", "missing outcome")),
                            flush=True,
                        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--parallel", default=7, type=int, choices=range(1, 8))
    args = parser.parse_args()
    cases = catalog()
    key = os.environ.get("DEEPSEEK_API_KEY") or getpass.getpass("DeepSeek API key: ")
    if not key:
        parser.error("set DEEPSEEK_API_KEY or enter a key")
    run(cases, MODES, REPETITIONS, args.parallel,
        lambda case, mode, repetition: invoke(case, mode, repetition, key), args.output)


if __name__ == "__main__":
    main()

"""dicts-fetch.py 与 models-fetch.py 共用的下载：Gitee 与 GitHub 上的附件一模一样，几个地址同时请求，先回来的用；断了或核对不上再换下一边。"""

from __future__ import annotations

import hashlib
import os
import sys
import urllib.parse
import urllib.request
from concurrent.futures import FIRST_COMPLETED, Future, ThreadPoolExecutor, wait
from pathlib import Path

# 单次读写的超时：连不上的那边（GitHub 在大陆常这样）拖着线程，脚本退出前要等它超时
TIMEOUT = 20


def release_hosts(variable: str, defaults: tuple[str, ...]) -> tuple[str, ...]:
    """可添加等价 HTTPS 分发源；缓存、锁文件和哈希校验仍使用原规则。"""
    value = os.environ.get(variable)
    if not value:
        return defaults
    url = urllib.parse.urlsplit(value)
    if url.scheme != "https" or not url.hostname or url.username or url.password or url.query or url.fragment:
        sys.exit(f"{variable} 必须为不含凭据、查询串或片段的 HTTPS 地址")
    return tuple(dict.fromkeys((value.rstrip("/"), *defaults)))


def open_url(url: str):
    request = urllib.request.Request(url, headers={"User-Agent": "yima-build"})
    return urllib.request.urlopen(request, timeout=TIMEOUT)


def host(response) -> str:
    """跳转后的下载地址带一长串签名，日志里只写主机。"""
    return urllib.parse.urlsplit(response.url).netloc


def race(urls: list[str]):
    """同时打开几个地址，按响应先后逐个交出；调用方用上一个就不再往下取，没用上的都关掉。"""
    pool = ThreadPoolExecutor(len(urls))
    pending: set[Future] = {pool.submit(open_url, url) for url in urls}
    ready: list[Future] = []
    try:
        while pending or ready:
            if not ready:
                done, pending = wait(pending, return_when=FIRST_COMPLETED)
                ready.extend(done)
            future = ready.pop(0)
            try:
                yield future.result()
            except OSError as error:
                print(f"  {error}", file=sys.stderr)
    finally:
        for future in [*ready, *pending]:
            future.add_done_callback(lambda f: f.exception() is None and f.result().close())
        pool.shutdown(wait=False)


def fetch_bytes(urls: list[str], limit: int = 2 * 1024 * 1024) -> bytes:
    for response in race(urls):
        with response:
            try:
                kind = response.headers.get_content_type()
                if response.status != 200 or kind not in ("application/json", "text/plain", "application/octet-stream"):
                    print(f"  {host(response)}: rejected metadata response", file=sys.stderr)
                    continue
                body = response.read(limit + 1)
                if len(body) > limit:
                    print(f"  {host(response)}: metadata exceeds size limit", file=sys.stderr)
                    continue
                return body
            except OSError as error:
                print(f"  {host(response)}: {error}", file=sys.stderr)
    sys.exit(f"all mirrors failed: {', '.join(urls)}")


def windows_temp_base(_min_free_bytes: int = 2 << 30) -> Path:
    """Windows 过程与临时目录统一固定为 D:\\ProgramData\\.Temp。"""
    return Path(r"D:\ProgramData\.Temp")


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as file:
        for block in iter(lambda: file.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def download(urls: list[str], expected: str, target: Path, expected_bytes: int | None = None) -> None:
    """先回来的那边下；断了或 SHA-256 对不上换下一边，都不行就停。"""
    partial = target.with_name(target.name + ".part")
    for response in race(urls):
        with response:
            try:
                if response.status != 200:
                    continue
                size = 0
                with partial.open("wb") as file:
                    for block in iter(lambda: response.read(1 << 20), b""):
                        size += len(block)
                        if expected_bytes is not None and size > expected_bytes:
                            raise OSError("response exceeds expected size")
                        file.write(block)
                if expected_bytes is not None and size != expected_bytes:
                    raise OSError("response differs from expected size")
            except OSError as error:
                print(f"  {host(response)}: {error}", file=sys.stderr)
                continue
        if sha256(partial) == expected:
            partial.replace(target)
            print(f"  {host(response)}")
            return
        print(f"  {host(response)}: SHA-256 mismatch", file=sys.stderr)
    partial.unlink(missing_ok=True)
    sys.exit(f"no mirror served a matching {target.name}")

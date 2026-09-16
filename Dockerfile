# syntax=docker/dockerfile:1.7
# cobalt — 単一バイナリのコンテナイメージ（design/01_requirements.md §7）
#
# ビルド段で cargo-leptos によりサーバ本体と WASM バンドルを生成し、実行段には
# バイナリと配布物のみを置く。DB は組込みのため外部サービスは不要。
#
# **BuildKit が要る**（`DOCKER_BUILDKIT=1`）。`--mount=type=cache` で cargo の
# 取得物と `target/` をビルドをまたいで残す。これが無いと1文字直すたびに依存を
# 全部組み直すことになり、CI が毎回30分を超える（`deploy/CI.md`）。

FROM rust:1-bookworm AS builder

# RocksDB のビルドに要る C/C++ ツールチェーン。**ソースより先に置く**
# ——ここが変わらない限り、この層は使い回せる。
RUN apt-get update \
    && apt-get install -y --no-install-recommends clang lld libclang-dev \
    && rm -rf /var/lib/apt/lists/*

# cargo-leptos は **rust-toolchain.toml を置く前に** 入れる。置いた後だと
# 固定した nightly で組むことになり、時間も危険も増える。
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    cargo install cargo-leptos --locked

WORKDIR /build

# 工具鎖だけ先に取り込み、ソースより前に用意しておく。版は
# `rust-toolchain.toml` が決める（`targets` に wasm が書いてあるので、
# `rustup show` だけで対象も入る）。
COPY rust-toolchain.toml ./
RUN rustup show

COPY . .

# **成果物は `/out` へ写す。** `target/` はキャッシュ側にあり、層には残らない
# ——同じ `RUN` の中で取り出さないと次の段から見えない。
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/build/target,sharing=locked \
    cargo leptos build --release \
    && mkdir -p /out/site \
    && cp target/release/cobalt-server /out/cobalt-server \
    && cp target/release/hash.txt /out/hash.txt \
    && cp -r target/site/. /out/site/

# 検査段。CI の「テスト」はこの段を組むことで走る（`deploy/CI.md`）。
# ビルド段のキャッシュをそのまま使うので、依存は組み直さない。
FROM builder AS test

RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/build/target,sharing=locked \
    cargo fmt --all -- --check \
    && cargo clippy --workspace --exclude cobalt-app --all-targets -- -D warnings \
    && cargo clippy -p cobalt-app --features ssr -- -D warnings \
    && cargo test --workspace --exclude cobalt-app \
    && cargo test -p cobalt-app

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

# 一般ユーザで動かす。データとストレージはボリュームで与える。
RUN useradd --system --create-home --uid 10001 cobalt
USER cobalt
WORKDIR /app

COPY --from=builder --chown=cobalt:cobalt /out/cobalt-server /app/cobalt-server
COPY --from=builder --chown=cobalt:cobalt /out/site /app/site
# **対応表も要る。** 配布物の名前に内容のハッシュが入っているので、その
# 対応表が無いと起動後の全要求が落ちる。読まれるのは `LEPTOS_SITE_ROOT` では
# なく**実行ファイルの隣**（配備報告 2026-09-09 F-01）。
COPY --from=builder --chown=cobalt:cobalt /out/hash.txt /app/hash.txt

ENV COBALT_DATA_DIR=/data/cobalt-db \
    COBALT_BIND=0.0.0.0:3000 \
    LEPTOS_SITE_ROOT=/app/site \
    LEPTOS_SITE_ADDR=0.0.0.0:3000 \
    RUST_LOG=info

# COBALT_ENCRYPTION_KEY は起動時に必ず与える（未設定なら起動を中止する）。
VOLUME ["/data", "/storage"]
EXPOSE 3000

ENTRYPOINT ["/app/cobalt-server"]

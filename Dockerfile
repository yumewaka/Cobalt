# cobalt — 単一バイナリのコンテナイメージ（design/01_requirements.md §7）
#
# ビルド段で cargo-leptos によりサーバ本体と WASM バンドルを生成し、実行段には
# バイナリと配布物のみを置く。DB は組込みのため外部サービスは不要。

FROM rust:1-bookworm AS builder

RUN rustup target add wasm32-unknown-unknown \
    && cargo install cargo-leptos --locked

WORKDIR /build
COPY . .

# RocksDB のビルドに必要な C/C++ ツールチェーン。
RUN apt-get update \
    && apt-get install -y --no-install-recommends clang lld libclang-dev \
    && rm -rf /var/lib/apt/lists/*

RUN cargo leptos build --release

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

# 一般ユーザで動かす。データとストレージはボリュームで与える。
RUN useradd --system --create-home --uid 10001 cobalt
USER cobalt
WORKDIR /app

COPY --from=builder --chown=cobalt:cobalt /build/target/release/cobalt-server /app/cobalt-server
COPY --from=builder --chown=cobalt:cobalt /build/target/site /app/site
# **対応表も要る。** 配布物の名前に内容のハッシュが入っているので、その
# 対応表が無いと起動後の全要求が落ちる。読まれるのは `LEPTOS_SITE_ROOT` では
# なく**実行ファイルの隣**（配備報告 2026-09-09 F-01）。
COPY --from=builder --chown=cobalt:cobalt /build/target/release/hash.txt /app/hash.txt

ENV COBALT_DATA_DIR=/data/cobalt-db \
    COBALT_BIND=0.0.0.0:3000 \
    LEPTOS_SITE_ROOT=/app/site \
    LEPTOS_SITE_ADDR=0.0.0.0:3000 \
    RUST_LOG=info

# COBALT_ENCRYPTION_KEY は起動時に必ず与える（未設定なら起動を中止する）。
VOLUME ["/data", "/storage"]
EXPOSE 3000

ENTRYPOINT ["/app/cobalt-server"]

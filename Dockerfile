FROM rust:slim-bookworm AS builder
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY static ./static
RUN cargo build --release

FROM node:22-bookworm-slim
ARG CUSTOM_INSTALL_CMD=""

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    git \
    curl \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL https://antigravity.google/cli/install.sh | bash \
    && npm install -g \
        @agentclientprotocol/codex-acp \
        @agentclientprotocol/claude-agent-acp \
        @google/gemini-cli \
        opencode-ai \
    && npm cache clean --force \
    && if [ -n "$CUSTOM_INSTALL_CMD" ]; then sh -c "$CUSTOM_INSTALL_CMD"; fi

WORKDIR /app
COPY --from=builder /app/target/release/acp-rest-platform /usr/local/bin/acp-rest-platform

ENV PATH="/root/.local/bin:$PATH"
ENV BIND_ADDR=0.0.0.0:3000
ENV WORKSPACES_DIR=/data/workspaces
EXPOSE 3000

CMD ["acp-rest-platform"]

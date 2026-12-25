# Imagem opcional do orbit-server (Linux ARM64 / x86_64).
# Aviso: o container precisa das ferramentas de cada projeto (git, node, rust, claude, codex, agy)
# montadas ou instaladas; para a maquina Oracle Always Free com Coolify, prefira a unidade
# systemd em `packaging/orbit-server.service` rodando como usuario dedicado `orbit`.

FROM rust:1.86-bookworm AS builder
WORKDIR /src
COPY . .
RUN cargo build --release --package orbit-server

FROM debian:bookworm-slim
# DL3008 ignorado de proposito: fixar a versao exata de cada pacote apt
# quebraria o build quando o repositorio do bookworm removesse aquela
# versao; a imagem e opcional e deve pegar as correcoes da base atual.
# hadolint ignore=DL3008
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates git curl bash openssh-client \
    && rm -rf /var/lib/apt/lists/* \
    && useradd -m -u 10001 -s /bin/bash orbit \
    && mkdir -p /home/orbit/.config/orbit-server /home/orbit/.local/state/orbit-server /home/orbit/projects \
    && chown -R orbit:orbit /home/orbit

COPY --from=builder /src/target/release/orbit-server /usr/local/bin/orbit-server

# UID numerico do usuario orbit criado acima (mesmo usuario, sem nome).
USER 10001
WORKDIR /home/orbit
ENV ORBIT_SERVER_CONFIG=/home/orbit/.config/orbit-server/config.toml
ENV ORBIT_SERVER_STATE_DIR=/home/orbit/.local/state/orbit-server
ENV ORBIT_SERVER_SOCKET=/home/orbit/.local/state/orbit-server/orbit-server.sock

ENTRYPOINT ["/usr/local/bin/orbit-server", "run"]

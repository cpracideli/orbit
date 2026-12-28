#!/usr/bin/env bash
# Instala o orbit-server no Linux automatizando os passos de docs/SERVER.md
# (Instalacao): usuario dedicado, binario da release com SHA256SUMS e
# assinatura conferidos, config.toml de exemplo e unidade systemd.
#
# Uso: sudo bash packaging/install-server.sh [versao]
#      sudo bash packaging/install-server.sh --update-helper-only
#   versao opcional (ex.: 0.89.0 ou v0.89.0); sem ela, usa a release mais
#   recente. Tambem pode vir da variavel ORBIT_VERSION.
#   --update-helper-only installs only the root systemd update helper units
#   (orbit-server-update.path and .service) without touching an existing
#   orbit-server.service, config.toml, or binary.
#
# Pode rodar duas vezes sem quebrar: nao sobrescreve um config.toml
# existente e guarda o binario anterior em orbit-server.anterior.
# Nao pareia nem inicia o servico: so mostra os proximos comandos.
set -euo pipefail

REPO="cpracideli/orbit"
SERVICE_USER="orbit"
BIN_PATH="/usr/local/bin/orbit-server"
CONFIG_DIR="/etc/orbit-server"
CONFIG_PATH="$CONFIG_DIR/config.toml"
UNIT_PATH="/etc/systemd/system/orbit-server.service"
UPDATE_PATH_UNIT="/etc/systemd/system/orbit-server-update.path"
UPDATE_SERVICE_UNIT="/etc/systemd/system/orbit-server-update.service"
PROJECTS_DIR="/home/orbit/projects"
UPDATE_HELPER_ONLY=0

die() {
    echo "erro: $*" >&2
    exit 1
}

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
    echo "Uso: sudo bash packaging/install-server.sh [versao]"
    echo "     sudo bash packaging/install-server.sh --update-helper-only"
    echo "  versao opcional (ex.: 0.89.0); sem ela, instala a release mais recente."
    echo "  --update-helper-only  installs only the systemd update helper units without overwriting orbit-server.service."
    exit 0
fi

if [[ "${1:-}" == "--update-helper-only" ]]; then
    if [[ $# -gt 1 ]]; then
        die "--update-helper-only does not take additional arguments."
    fi
    UPDATE_HELPER_ONLY=1
fi

[[ "$(uname -s)" == "Linux" ]] || die "este instalador e so para Linux."
[[ $EUID -eq 0 ]] || die "rode com sudo: sudo bash packaging/install-server.sh"

if command -v curl >/dev/null; then
    download() { curl -fsSL -o "$2" "$1"; }
elif command -v wget >/dev/null; then
    download() { wget -q -O "$2" "$1"; }
else
    download() { die "neither curl nor wget was found; install one of them to download the release."; }
fi

# Arquivos do repositorio: usa os locais quando o script roda de um clone;
# fora dele, baixa os mesmos arquivos da branch main.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
RAW_BASE="https://raw.githubusercontent.com/$REPO/main"

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

fetch_repo_file() {
    # $1 = caminho no repo, $2 = destino
    # So confia em arquivos locais quando o script esta em packaging/ (um
    # clone); solto em /tmp, ../ poderia conter arquivos de outro usuario.
    if [[ "${SCRIPT_DIR##*/}" == "packaging" && -f "$SCRIPT_DIR/../$1" ]]; then
        cp "$SCRIPT_DIR/../$1" "$2"
    else
        download "$RAW_BASE/$1" "$2" || die "nao consegui baixar $1 de $RAW_BASE."
    fi
}

install_update_helper() {
    fetch_repo_file "packaging/orbit-server-update.path" "$TMP_DIR/orbit-server-update.path"
    fetch_repo_file "packaging/orbit-server-update.service" "$TMP_DIR/orbit-server-update.service"
    install -m 0644 "$TMP_DIR/orbit-server-update.path" "$UPDATE_PATH_UNIT"
    install -m 0644 "$TMP_DIR/orbit-server-update.service" "$UPDATE_SERVICE_UNIT"
}

if [[ $UPDATE_HELPER_ONLY -eq 1 ]]; then
    [[ -x "$BIN_PATH" ]] || die "$BIN_PATH was not found; install orbit-server first."
    install_update_helper
    if command -v systemctl >/dev/null; then
        systemctl daemon-reload
        systemctl enable --now orbit-server-update.path
    fi
    echo "Update helper units installed at $UPDATE_PATH_UNIT and $UPDATE_SERVICE_UNIT."
    echo "Existing $UNIT_PATH and $CONFIG_PATH were not modified."
    exit 0
fi

case "$(uname -m)" in
    aarch64 | arm64) ASSET="orbit-server-linux-arm64" ;;
    x86_64 | amd64) ASSET="orbit-server-linux-x86_64" ;;
    *) die "arquitetura nao suportada: $(uname -m) (esperado arm64 ou x86_64)." ;;
esac

VERSION="${1:-${ORBIT_VERSION:-}}"
if [[ -n "$VERSION" ]]; then
    BASE_URL="https://github.com/$REPO/releases/download/v${VERSION#v}"
else
    BASE_URL="https://github.com/$REPO/releases/latest/download"
fi

command -v gpg >/dev/null || die "gpg nao encontrado; instale o gnupg para conferir a assinatura da release."
command -v sha256sum >/dev/null || die "sha256sum nao encontrado; instale o coreutils."
if ! command -v curl >/dev/null && ! command -v wget >/dev/null; then
    die "neither curl nor wget was found; install one of them to download the release."
fi

echo "Baixando $ASSET de $BASE_URL ..."
download "$BASE_URL/$ASSET" "$TMP_DIR/$ASSET" || die "download de $ASSET falhou."
download "$BASE_URL/SHA256SUMS" "$TMP_DIR/SHA256SUMS" || die "download de SHA256SUMS falhou."
download "$BASE_URL/SHA256SUMS.asc" "$TMP_DIR/SHA256SUMS.asc" || die "download de SHA256SUMS.asc falhou."
fetch_repo_file "docs/release-key.asc" "$TMP_DIR/release-key.asc"
fetch_repo_file "packaging/orbit-server.service" "$TMP_DIR/orbit-server.service"

# Assinatura primeiro: SHA256SUMS so vale se a assinatura conferir com a
# chave publica do projeto (docs/release-key.asc).
echo "Conferindo a assinatura de SHA256SUMS ..."
mkdir -m 0700 "$TMP_DIR/gnupg"
gpg --homedir "$TMP_DIR/gnupg" --batch --quiet --import "$TMP_DIR/release-key.asc" \
    || die "nao consegui importar docs/release-key.asc."
gpg --homedir "$TMP_DIR/gnupg" --batch --verify "$TMP_DIR/SHA256SUMS.asc" "$TMP_DIR/SHA256SUMS" \
    || die "assinatura de SHA256SUMS NAO confere; nada foi instalado."

echo "Conferindo o SHA-256 de $ASSET ..."
EXPECTED="$(awk -v asset="$ASSET" '$2 == asset { print $1 }' "$TMP_DIR/SHA256SUMS")"
[[ -n "$EXPECTED" ]] || die "$ASSET nao aparece no SHA256SUMS assinado; nada foi instalado."
ACTUAL="$(sha256sum "$TMP_DIR/$ASSET" | awk '{ print $1 }')"
[[ "$ACTUAL" == "$EXPECTED" ]] || die "SHA-256 de $ASSET nao confere; nada foi instalado."

# Usuario dedicado, fora do grupo docker (o Coolify controla o Docker).
if id "$SERVICE_USER" >/dev/null 2>&1; then
    echo "Usuario $SERVICE_USER ja existe."
else
    echo "Criando o usuario $SERVICE_USER ..."
    useradd -m -s /bin/bash "$SERVICE_USER"
fi
if id -nG "$SERVICE_USER" | tr ' ' '\n' | grep -qx docker; then
    die "o usuario $SERVICE_USER esta no grupo docker; tire-o do grupo (gpasswd -d $SERVICE_USER docker) e rode de novo."
fi

mkdir -p "$CONFIG_DIR"
# /home/orbit pertence ao usuario orbit: cria a pasta como ele, sem chown como
# root (um link simbolico ali faria o root entregar o alvo ao orbit).
runuser -u "$SERVICE_USER" -- mkdir -p "$PROJECTS_DIR" \
    || die "o usuario $SERVICE_USER nao conseguiu criar $PROJECTS_DIR; confira o dono da pasta."

# So guarda o anterior se o binario mudou: rodar de novo nao apaga o rollback.
if [[ -f "$BIN_PATH" ]] && ! cmp -s "$BIN_PATH" "$TMP_DIR/$ASSET"; then
    cp -p "$BIN_PATH" "$BIN_PATH.anterior"
    echo "Binario anterior guardado em $BIN_PATH.anterior."
fi
install -m 0755 "$TMP_DIR/$ASSET" "$BIN_PATH"
echo "Instalado: $("$BIN_PATH" --version)"

if [[ -f "$CONFIG_PATH" ]]; then
    echo "$CONFIG_PATH ja existe; mantido como esta."
else
    cat >"$CONFIG_PATH" <<'EOF'
relay_url = "https://seu-relay.exemplo.com"
server_name = "Oracle ARM"
allowed_roots = ["/home/orbit/projects"]
# Opcional: omita ou deixe 0 para sem limite artificial de sessoes
# max_sessions = 0
# default_shell = "/bin/bash"
# Opcional: a fila de pedidos segue sozinha depois que o servidor reinicia (padrao: volta pausada)
# resume_queue_after_restart = true

[[workspace]]
name = "orbit"
path = "/home/orbit/projects/orbit"
EOF
    chown "root:$SERVICE_USER" "$CONFIG_PATH"
    chmod 0640 "$CONFIG_PATH"
    echo "Config de exemplo criado em $CONFIG_PATH (edite o relay_url antes de iniciar)."
fi

install -m 0644 "$TMP_DIR/orbit-server.service" "$UNIT_PATH"
install_update_helper
if command -v systemctl >/dev/null; then
    systemctl daemon-reload
fi
echo "Unidade instalada em $UNIT_PATH (servico nao iniciado)."
echo "Update helper units installed at $UPDATE_PATH_UNIT and $UPDATE_SERVICE_UNIT."

cat <<EOF

Proximos passos (docs/SERVER.md):
  1. Edite $CONFIG_PATH (relay_url, server_name, allowed_roots).
  2. Faca login dos agentes como o usuario $SERVICE_USER:
       sudo -iu $SERVICE_USER
       export CLAUDE_CONFIG_DIR=\$HOME/.claude
       claude login   # e codex login, agy auth login
       exit
  3. Inicie o servico:
       sudo systemctl enable --now orbit-server orbit-server-update.path
       sudo systemctl status orbit-server
  4. Pareie um aparelho:
       sudo -u $SERVICE_USER ORBIT_SERVER_SOCKET=/run/orbit-server/orbit-server.sock orbit-server pair
EOF

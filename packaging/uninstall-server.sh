#!/usr/bin/env bash
# Desinstala o orbit-server instalado por packaging/install-server.sh (ou
# pelos passos manuais de docs/SERVER.md): para e desabilita o servico
# systemd e remove a unidade e o binario.
#
# Uso: sudo bash packaging/uninstall-server.sh [--purge] [--yes] [--dry-run]
#   --purge    tambem apaga a configuracao (/etc/orbit-server) e o estado
#              (/var/lib/orbit-server: identidade, aparelhos pareados, push
#              e fila). Sem --purge, os dois ficam intactos para reinstalar.
#   --yes, -y  nao pergunta (confirmacao nao interativa). Com --purge, a
#              combinacao --purge --yes e a confirmacao do apagamento.
#   --dry-run  so mostra o plano; nao para nada nem apaga nada.
#
# Sem --yes, pede confirmacao no terminal; com --purge, pede para digitar
# APAGAR. Pode rodar duas vezes: o que ja nao existe e apenas relatado.
# Nunca apaga o usuario orbit, /home/orbit, os projetos nem os logins dos
# agentes, nem mesmo com --purge. So mexe nos caminhos fixos abaixo; se um
# deles for um link simbolico para outro lugar, recusa apagar o alvo.
#
# ORBIT_UNINSTALL_ROOT (testes): prefixa todos os caminhos com essa pasta,
# nao chama o systemctl e nao exige root. Nao use numa instalacao real.
set -euo pipefail

PURGE=0
ASSUME_YES=0
DRY_RUN=0

usage() {
    echo "Uso: sudo bash packaging/uninstall-server.sh [--purge] [--yes] [--dry-run]"
    echo "  --purge    tambem apaga /etc/orbit-server e /var/lib/orbit-server"
    echo "  --yes, -y  nao pergunta (com --purge, confirma o apagamento)"
    echo "  --dry-run  so mostra o plano, sem parar nem apagar nada"
}

die() {
    echo "erro: $*" >&2
    exit 1
}

for arg in "$@"; do
    case "$arg" in
        --purge) PURGE=1 ;;
        --yes | -y) ASSUME_YES=1 ;;
        --dry-run) DRY_RUN=1 ;;
        -h | --help)
            usage
            exit 0
            ;;
        *)
            echo "erro: opcao desconhecida: $arg" >&2
            usage >&2
            exit 2
            ;;
    esac
done

ROOT="${ORBIT_UNINSTALL_ROOT:-}"
if [[ -n "$ROOT" ]]; then
    # Prefixo de teste: absoluto, sem ".." e nunca a raiz de verdade.
    [[ "$ROOT" == /* ]] || die "ORBIT_UNINSTALL_ROOT deve ser um caminho absoluto: $ROOT"
    [[ "$ROOT" != "/" ]] || die "ORBIT_UNINSTALL_ROOT nao pode ser /."
    case "/$ROOT/" in
        */../*) die "ORBIT_UNINSTALL_ROOT nao pode conter ..: $ROOT" ;;
    esac
    ROOT="${ROOT%/}"
fi

# Caminhos fixos da instalacao (docs/SERVER.md e packaging/install-server.sh).
# Nada aqui vem de argumento: o script so apaga estes lugares conhecidos.
BIN_PATH="$ROOT/usr/local/bin/orbit-server"
BIN_BACKUP="$ROOT/usr/local/bin/orbit-server.anterior"
BIN_PREVIOUS="$ROOT/usr/local/bin/orbit-server.previous"
UNIT_PATH="$ROOT/etc/systemd/system/orbit-server.service"
UPDATE_PATH_UNIT="$ROOT/etc/systemd/system/orbit-server-update.path"
UPDATE_SERVICE_UNIT="$ROOT/etc/systemd/system/orbit-server-update.service"
DROPIN_DIR="$ROOT/etc/systemd/system/orbit-server.service.d"
DROPIN_PATH="$DROPIN_DIR/claude.conf"
WANTS_LINK="$ROOT/etc/systemd/system/multi-user.target.wants/orbit-server.service"
UPDATE_WANTS_LINK="$ROOT/etc/systemd/system/multi-user.target.wants/orbit-server-update.path"
CONFIG_DIR="$ROOT/etc/orbit-server"
STATE_DIR="$ROOT/var/lib/orbit-server"
UPDATE_STATE_DIR="$ROOT/var/lib/orbit-server-update"
RUNTIME_DIR="$ROOT/run/orbit-server"

[[ "$(uname -s)" == "Linux" ]] || die "este desinstalador e so para Linux."
if [[ $DRY_RUN -eq 0 && -z "$ROOT" && $EUID -ne 0 ]]; then
    die "rode com sudo: sudo bash packaging/uninstall-server.sh"
fi

# Recusa apagar por link simbolico: o alvo pode ser de outra instalacao.
refuse_symlink() {
    # $1 = caminho, $2 = descricao
    if [[ -L "$1" ]]; then
        die "$2 e um link simbolico ($1 -> $(readlink "$1")); nao vou apagar o alvo. Remova manualmente se for o que voce quer."
    fi
}

# Conferencias antes de qualquer mudanca: caminho conhecido, mas com
# conteudo estranho, para o script em vez de apagar no escuro.
if [[ -e "$BIN_PATH" && ! -f "$BIN_PATH" && ! -L "$BIN_PATH" ]]; then
    die "$BIN_PATH existe mas nao e um arquivo; nao vou mexer."
fi
if [[ -f "$UNIT_PATH" && ! -L "$UNIT_PATH" ]] && ! grep -q 'orbit-server' "$UNIT_PATH"; then
    die "$UNIT_PATH nao parece ser a unidade do orbit-server; nao vou mexer."
fi
if [[ $PURGE -eq 1 ]]; then
    refuse_symlink "$CONFIG_DIR" "a pasta de configuracao"
    refuse_symlink "$STATE_DIR" "a pasta de estado"
    refuse_symlink "$UPDATE_STATE_DIR" "the update helper state directory"
fi
refuse_symlink "$RUNTIME_DIR" "a pasta de runtime"

show_path() {
    # $1 = caminho, $2 = o que acontece com ele
    if [[ -e "$1" || -L "$1" ]]; then
        echo "  $2: $1"
    else
        echo "  ja ausente: $1"
    fi
}

echo "Plano de desinstalacao do orbit-server:"
if [[ -n "$ROOT" ]]; then
    echo "  (prefixo de teste ORBIT_UNINSTALL_ROOT=$ROOT; systemctl nao sera chamado)"
elif command -v systemctl >/dev/null; then
    echo "  para e desabilita: servico systemd orbit-server"
else
    echo "  systemctl nao encontrado; so os arquivos serao removidos"
fi
show_path "$UNIT_PATH" "remove a unidade"
show_path "$UPDATE_PATH_UNIT" "remove update helper path unit"
show_path "$UPDATE_SERVICE_UNIT" "remove update helper service unit"
show_path "$DROPIN_PATH" "remove o drop-in conhecido"
show_path "$BIN_PATH" "remove o binario"
show_path "$BIN_BACKUP" "remove o binario anterior (rollback)"
show_path "$BIN_PREVIOUS" "remove previous binary backup (self-update rollback)"
show_path "$RUNTIME_DIR" "remove a pasta de runtime (socket)"
if [[ $PURGE -eq 1 ]]; then
    show_path "$CONFIG_DIR" "APAGA a configuracao (--purge)"
    show_path "$STATE_DIR" "APAGA o estado (--purge): identidade, aparelhos, push, fila"
    show_path "$UPDATE_STATE_DIR" "DELETE update helper state (--purge)"
else
    echo "  mantem: $CONFIG_DIR (configuracao; use --purge para apagar)"
    echo "  mantem: $STATE_DIR (estado; use --purge para apagar)"
fi
echo "  nunca apaga: usuario orbit, /home/orbit, projetos e logins dos agentes"

if [[ $DRY_RUN -eq 1 ]]; then
    echo "Dry-run: nada foi parado nem apagado."
    exit 0
fi

# Confirmacao: interativa por padrao; --yes e a forma nao interativa.
if [[ $ASSUME_YES -eq 0 ]]; then
    [[ -t 0 ]] || die "sem terminal para confirmar; rode de novo com --yes se tiver certeza."
    if [[ $PURGE -eq 1 ]]; then
        echo "O --purge apaga configuracao e estado sem volta (sem a identidade,"
        echo "todos os aparelhos precisam parear de novo)."
        read -r -p "Digite APAGAR para confirmar: " reply
        [[ "$reply" == "APAGAR" ]] || die "confirmacao nao confere; nada foi feito."
    else
        read -r -p "Continuar? [s/N] " reply
        case "$reply" in
            s | S | sim | Sim | SIM) ;;
            *) die "cancelado; nada foi feito." ;;
        esac
    fi
fi

# Para e desabilita o servico antes de tirar a unidade e o binario.
if [[ -z "$ROOT" ]] && command -v systemctl >/dev/null; then
    systemctl stop orbit-server-update.path orbit-server-update.service >/dev/null 2>&1 || true
    systemctl disable orbit-server-update.path >/dev/null 2>&1 || true
    if systemctl is-active --quiet orbit-server; then
        echo "Parando o servico orbit-server ..."
        systemctl stop orbit-server || die "nao consegui parar o servico; nada foi removido."
    fi
    if systemctl is-active --quiet orbit-server; then
        die "o servico continua ativo; nada foi removido."
    fi
    # disable tambem tira o link de multi-user.target.wants. Se a unidade
    # ja nao existir, o disable falha e o link e tratado abaixo.
    systemctl disable orbit-server >/dev/null 2>&1 || true
fi

remove_file() {
    # $1 = caminho, $2 = descricao. Link simbolico: apaga so o link.
    if [[ -L "$1" ]]; then
        rm -f -- "$1"
        echo "Removido (so o link, alvo mantido): $1"
    elif [[ -f "$1" ]]; then
        rm -f -- "$1"
        echo "Removido: $1"
    elif [[ -e "$1" ]]; then
        die "$2 existe mas nao e arquivo nem link: $1; nao vou mexer."
    else
        echo "Ja ausente: $1"
    fi
}

remove_file "$UNIT_PATH" "a unidade"
remove_file "$UPDATE_PATH_UNIT" "update helper path unit"
remove_file "$UPDATE_SERVICE_UNIT" "update helper service unit"
remove_file "$DROPIN_PATH" "o drop-in"
# A pasta de drop-ins so sai se ficar vazia: drop-in de outra pessoa fica.
if [[ -d "$DROPIN_DIR" && ! -L "$DROPIN_DIR" ]]; then
    if rmdir -- "$DROPIN_DIR" 2>/dev/null; then
        echo "Removido: $DROPIN_DIR"
    else
        echo "Mantido (tem outros arquivos): $DROPIN_DIR"
    fi
fi
# Link de enable que o disable nao tirou: so sai se apontar para a unidade.
if [[ -L "$WANTS_LINK" ]]; then
    case "$(readlink "$WANTS_LINK")" in
        "$UNIT_PATH" | ../orbit-server.service | /etc/systemd/system/orbit-server.service)
            rm -f -- "$WANTS_LINK"
            echo "Removido: $WANTS_LINK"
            ;;
        *)
            echo "Mantido (aponta para outro lugar): $WANTS_LINK -> $(readlink "$WANTS_LINK")"
            ;;
    esac
fi

if [[ -L "$UPDATE_WANTS_LINK" ]]; then
    case "$(readlink "$UPDATE_WANTS_LINK")" in
        "$UPDATE_PATH_UNIT" | ../orbit-server-update.path | /etc/systemd/system/orbit-server-update.path)
            rm -f -- "$UPDATE_WANTS_LINK"
            echo "Removed: $UPDATE_WANTS_LINK"
            ;;
        *)
            echo "Kept (points elsewhere): $UPDATE_WANTS_LINK -> $(readlink "$UPDATE_WANTS_LINK")"
            ;;
    esac
fi

if [[ -z "$ROOT" ]] && command -v systemctl >/dev/null; then
    systemctl daemon-reload || true
    systemctl reset-failed orbit-server orbit-server-update.path orbit-server-update.service >/dev/null 2>&1 || true
fi

remove_file "$BIN_PATH" "o binario"
remove_file "$BIN_BACKUP" "o binario anterior"
remove_file "$BIN_PREVIOUS" "previous binary backup"

# Runtime e efemero (socket): o systemd ja remove ao parar; sobra so se o
# servico rodava fora dele. Link simbolico ja foi recusado acima.
if [[ -d "$RUNTIME_DIR" ]]; then
    rm -rf -- "$RUNTIME_DIR"
    echo "Removido: $RUNTIME_DIR"
else
    echo "Ja ausente: $RUNTIME_DIR"
fi

remove_dir_purge() {
    # $1 = exact expected path, $2 = description. rm -rf only on these three.
    case "$1" in
        "$ROOT/etc/orbit-server" | "$ROOT/var/lib/orbit-server" | "$ROOT/var/lib/orbit-server-update") ;;
        *) die "caminho inesperado para --purge: $1" ;;
    esac
    refuse_symlink "$1" "$2"
    if [[ -d "$1" ]]; then
        rm -rf -- "$1"
        echo "Apagado (--purge): $1"
    elif [[ -e "$1" ]]; then
        die "$2 existe mas nao e uma pasta: $1; nao vou mexer."
    else
        echo "Ja ausente: $1"
    fi
}

if [[ $PURGE -eq 1 ]]; then
    remove_dir_purge "$CONFIG_DIR" "a pasta de configuracao"
    remove_dir_purge "$STATE_DIR" "a pasta de estado"
    remove_dir_purge "$UPDATE_STATE_DIR" "the update helper state directory"
else
    echo "Mantidos: $CONFIG_DIR e $STATE_DIR (reinstalar reaproveita; --purge apaga)."
fi

echo "Desinstalacao concluida. Usuario orbit, /home/orbit e projetos nao foram tocados."

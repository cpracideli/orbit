#!/usr/bin/env bash
# Testes de packaging/check-release-version.sh com repos de mentira em
# pasta temporaria: tag certa, tag divergente do Cargo.toml, CHANGELOG
# sem a secao, secao vazia, tag invalida e versao fora de
# [workspace.package] sendo ignorada.
#
# Uso: bash packaging/check-release-version.test.sh
set -uo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
check="$script_dir/check-release-version.sh"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

failures=0

# Monta um repo minimo: $1 = pasta, $2 = versao do Cargo.toml,
# $3 = corpo do CHANGELOG.md.
make_repo() {
    mkdir -p "$1"
    cat >"$1/Cargo.toml" <<EOF
[workspace]
members = ["apps/orbit"]

[workspace.package]
version = "$2"
edition = "2021"
EOF
    printf '%s\n' "$3" >"$1/CHANGELOG.md"
}

# $1 = nome do caso, $2 = codigo esperado, $3 = trecho esperado na saida,
# resto = argumentos do script.
run_case() {
    local name="$1" expected_code="$2" expected_text="$3"
    shift 3
    local output code
    output="$(bash "$check" "$@" 2>&1)"
    code=$?
    if [[ "$code" -ne "$expected_code" ]]; then
        echo "FALHOU: $name (codigo $code, esperado $expected_code)"
        echo "  saida: $output"
        failures=$((failures + 1))
    elif [[ "$output" != *"$expected_text"* ]]; then
        echo "FALHOU: $name (saida sem '$expected_text')"
        echo "  saida: $output"
        failures=$((failures + 1))
    else
        echo "ok: $name"
    fi
}

changelog_ok='# Changelog

## [Unreleased]

## [1.2.3] - 2026-01-01

### Added
- Coisa nova.
'

make_repo "$tmp/ok" "1.2.3" "$changelog_ok"
run_case "tag certa" 0 "ok: tag v1.2.3" v1.2.3 "$tmp/ok"

run_case "tag divergente do Cargo.toml" 1 "diverge do Cargo.toml" v1.2.4 "$tmp/ok"

make_repo "$tmp/sem-secao" "1.2.3" '# Changelog

## [Unreleased]

- Ainda nao saiu.
'
run_case "CHANGELOG sem a secao" 1 "sem secao '## [1.2.3]'" v1.2.3 "$tmp/sem-secao"

make_repo "$tmp/secao-vazia" "1.2.3" '# Changelog

## [1.2.3] - 2026-01-01

## [1.2.2] - 2025-12-01

- Versao anterior.
'
run_case "secao vazia" 1 "esta vazia" v1.2.3 "$tmp/secao-vazia"

run_case "tag invalida" 2 "tag invalida" 1.2.3 "$tmp/ok"
run_case "tag sem patch" 2 "tag invalida" v1.2 "$tmp/ok"
run_case "sem argumentos" 2 "Uso:"
run_case "raiz inexistente" 2 "nao achei" v1.2.3 "$tmp/nao-existe"

# Versao parecida nao casa: [1.2.30] nao e a secao de v1.2.3, e o ponto
# da versao nao funciona como coringa de regex ([1x2x3] tambem nao).
make_repo "$tmp/parecida" "1.2.3" '# Changelog

## [1.2.30] - 2026-01-02

- Outra versao.

## [1x2x3] - 2026-01-01

- Nem versao e.
'
run_case "secao parecida nao casa" 1 "sem secao '## [1.2.3]'" v1.2.3 "$tmp/parecida"

# Pre-release: tag e Cargo.toml com sufixo, secao com o mesmo sufixo.
make_repo "$tmp/pre" "1.3.0-beta.1" '# Changelog

## [1.3.0-beta.1] - 2026-01-01

- Beta.
'
run_case "pre-release certa" 0 "ok: tag v1.3.0-beta.1" v1.3.0-beta.1 "$tmp/pre"

# So [workspace.package] conta: um version = solto em outra secao antes
# dela nao pode ser lido como a versao do workspace.
mkdir -p "$tmp/outra-secao"
cat >"$tmp/outra-secao/Cargo.toml" <<'EOF'
[workspace]
members = ["apps/orbit"]

[profile.release]
version = "9.9.9"

[workspace.package]
version = "1.2.3"
EOF
printf '%s\n' "$changelog_ok" >"$tmp/outra-secao/CHANGELOG.md"
run_case "ignora version fora de workspace.package" 0 "ok: tag v1.2.3" v1.2.3 "$tmp/outra-secao"

if [[ "$failures" -ne 0 ]]; then
    echo "$failures caso(s) falharam" >&2
    exit 1
fi
echo "todos os casos passaram"

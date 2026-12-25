#!/usr/bin/env bash
# Confere que uma tag de release (vX.Y.Z) bate com a versao do workspace
# no Cargo.toml e que o CHANGELOG.md tem uma secao nao vazia para ela.
#
# Uso: bash packaging/check-release-version.sh <tag> [raiz-do-repo]
#   tag           ex.: v0.93.0 (pre-release tambem: v0.94.0-beta.1)
#   raiz-do-repo  opcional; padrao: a pasta acima deste script
#
# Sai com 0 se estiver tudo certo, 1 se a tag divergir do Cargo.toml ou
# faltar a secao do CHANGELOG, e 2 em erro de uso (tag invalida, arquivo
# ausente, versao nao encontrada). O CI roda isto nas tags v* (job check
# do .github/workflows/ci.yml), antes de qualquer release ser publicada.
set -euo pipefail

die() {
    echo "erro: $*" >&2
    exit 1
}

usage() {
    echo "Uso: bash packaging/check-release-version.sh <tag> [raiz-do-repo]" >&2
    echo "  tag no formato vX.Y.Z, por exemplo v0.93.0" >&2
    exit 2
}

tag="${1:-}"
[[ -n "$tag" ]] || usage
[[ $# -le 2 ]] || usage

if [[ ! "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+(\.[0-9A-Za-z]+)*)?$ ]]; then
    echo "erro: tag invalida: '$tag' (esperado vX.Y.Z, ex.: v0.93.0)" >&2
    exit 2
fi
version="${tag#v}"

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="${2:-$(dirname "$script_dir")}"
cargo_toml="$root/Cargo.toml"
changelog="$root/CHANGELOG.md"

[[ -f "$cargo_toml" ]] || { echo "erro: nao achei $cargo_toml" >&2; exit 2; }
[[ -f "$changelog" ]] || { echo "erro: nao achei $changelog" >&2; exit 2; }

# A versao que vale e a de [workspace.package]; os pacotes usam
# version.workspace = true e as dependencias tem versao propria, entao
# so a linha version = "..." dentro dessa secao conta.
cargo_version="$(
    awk '
        /^\[workspace\.package\][[:space:]]*$/ { in_section = 1; next }
        /^\[/ { in_section = 0 }
        in_section && /^version[[:space:]]*=/ {
            line = $0
            sub(/^version[[:space:]]*=[[:space:]]*"/, "", line)
            sub(/".*$/, "", line)
            print line
            exit
        }
    ' "$cargo_toml"
)"

if [[ -z "$cargo_version" ]]; then
    echo "erro: nao achei version em [workspace.package] de $cargo_toml" >&2
    exit 2
fi

if [[ "$cargo_version" != "$version" ]]; then
    die "tag $tag diverge do Cargo.toml: [workspace.package] version = \"$cargo_version\" (esperado \"$version\"); ajuste a versao ou recrie a tag"
fi

# Secao no formato do Keep a Changelog: "## [X.Y.Z] - AAAA-MM-DD" (a data
# e opcional aqui). Comparacao literal do prefixo, sem regex, para os
# pontos da versao nao casarem com qualquer caractere. A secao precisa
# ter algum conteudo antes do proximo titulo "## ".
section_state="$(
    awk -v heading="## [$version]" '
        index($0, heading) == 1 {
            rest = substr($0, length(heading) + 1)
            if (rest == "" || rest ~ /^[[:space:]]/) { found = 1; next }
        }
        found && /^## / { exit }
        found && /[^[:space:]]/ { content = 1 }
        END {
            if (!found) print "missing"
            else if (!content) print "empty"
            else print "ok"
        }
    ' "$changelog"
)"

case "$section_state" in
    ok) ;;
    empty)
        die "a secao '## [$version]' do CHANGELOG.md esta vazia; descreva as mudancas da release ou remova a tag"
        ;;
    *)
        die "CHANGELOG.md sem secao '## [$version]'; adicione a secao da release (movendo o [Unreleased]) ou recrie a tag"
        ;;
esac

echo "ok: tag $tag = Cargo.toml $cargo_version, com secao '## [$version]' no CHANGELOG.md"

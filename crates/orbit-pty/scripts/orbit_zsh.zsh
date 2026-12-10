# Orbit shell integration for Zsh (OSC 133 + OSC 633;P CWD)
# Chains existing precmd/preexec hooks and PROMPT (starship/oh-my-zsh/powerlevel10k).

if [[ -n "${__ORBIT_SHELL_INTEGRATION_LOADED:-}" ]]; then
    return 0
fi

[[ -o interactive ]] || return 0

__ORBIT_SHELL_INTEGRATION_LOADED=1
__orbit_in_command=0
__orbit_start_us=""
zmodload zsh/datetime 2>/dev/null || true

autoload -Uz add-zsh-hook

__orbit_escape() {
    local s="$1"
    s="${s//\\/\\x5c}"
    s="${s//;/\\x3b}"
    s="${s//$'\n'/\\x0a}"
    s="${s//$'\r'/\\x0d}"
    REPLY="$s"
}

__orbit_precmd_start() {
    local __orbit_exit=$?
    if (( __orbit_in_command )); then
        local __orbit_start="${__orbit_start_us//./}"
        local __orbit_end="${EPOCHREALTIME:-}"
        __orbit_end="${__orbit_end//./}"
        if [[ "$__orbit_start" =~ '^[0-9]+$' && "$__orbit_end" =~ '^[0-9]+$' ]]; then
            local __orbit_duration_us=$((__orbit_end - __orbit_start))
            if (( __orbit_duration_us >= 0 )); then
                printf '\033]133;D;%d;dur_us=%s\007' "$__orbit_exit" "$__orbit_duration_us"
            else
                printf '\033]133;D;%d\007' "$__orbit_exit"
            fi
        else
            printf '\033]133;D;%d\007' "$__orbit_exit"
        fi
        __orbit_in_command=0
        __orbit_start_us=""
    fi
    return "$__orbit_exit"
}

__orbit_precmd_end() {
    local __orbit_exit=$?

    __orbit_escape "$PWD"
    printf '\033]633;P;Cwd=%s\007' "$REPLY"

    # Re-wrap PROMPT if a prompt engine (starship/p10k) rewrote it
    if [[ "$PROMPT" != *']133;A'* ]]; then
        PROMPT=$'%{\033]133;A\007%}'"$PROMPT"$'%{\033]133;B\007%}'
    fi

    return "$__orbit_exit"
}

__orbit_preexec() {
    __orbit_in_command=1
    __orbit_start_us="${EPOCHREALTIME:-}"
    __orbit_escape "$1"
    printf '\033]133;E;%s\007\033]133;C\007' "$REPLY"
}

# Prepend __orbit_precmd_start so it captures $? before other precmd hooks,
# and append __orbit_precmd_end so it wraps PROMPT after starship/p10k updates it.
typeset -ga precmd_functions
precmd_functions=(__orbit_precmd_start "${precmd_functions[@]}")
add-zsh-hook precmd __orbit_precmd_end
add-zsh-hook preexec __orbit_preexec
